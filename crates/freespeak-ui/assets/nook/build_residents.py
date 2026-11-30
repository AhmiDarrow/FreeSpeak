"""Bake resident portraits, seamless loops and habitats from the four original 4x4 art sheets.

Pass the idle, play, sleep and habitat sheets in that order. The runtime only reads WebP.
"""

import argparse
from pathlib import Path

import cv2
import numpy as np
from PIL import Image, ImageFilter

# Articulated detail, swing in x/y pixels, secondary rhythm and idle frame time.
CAST = {
    "echo": (0.72, 0.24, 4, -5, 2, 115),
    "parcel": (0.76, 0.28, 6, -7, 1, 105),
    "wick": (0.76, 0.55, 7, 2, 1, 145),
    "smudge": (0.81, 0.28, 5, -7, 2, 110),
    "fader": (0.70, 0.58, 2, 5, 2, 125),
    "bonus": (0.49, 0.29, 2, -8, 2, 95),
    "stub": (0.28, 0.55, -4, -4, 1, 105),
    "dewey": (0.64, 0.30, 3, -3, 1, 165),
    "lyra": (0.64, 0.24, -4, -6, 1, 110),
    "hertz": (0.20, 0.58, -6, -6, 2, 135),
    "cinder": (0.21, 0.40, 5, -6, 2, 105),
    "riffle": (0.67, 0.55, -6, -4, 1, 120),
    "purl": (0.78, 0.44, 5, -6, 1, 125),
}
SIDE = 320
Y, X = np.mgrid[:SIDE, :SIDE].astype(np.float32)
TAU = 2 * np.pi


def tile(sheet, i):
    x, y = i % 4, i // 4
    return sheet.crop(
        tuple(
            round(v)
            for v in (
                x * sheet.width / 4,
                y * sheet.height / 4,
                (x + 1) * sheet.width / 4,
                (y + 1) * sheet.height / 4,
            )
        )
    )


def matte(image, pixel):
    rgb = np.asarray(
        image.resize(
            (SIDE, SIDE),
            Image.Resampling.NEAREST if pixel else Image.Resampling.LANCZOS,
        ),
        dtype=np.float32,
    )
    bg = np.median(np.concatenate([rgb[0], rgb[-1], rgb[:, 0], rgb[:, -1]]), axis=0)
    alpha = np.clip((np.max(np.abs(rgb - bg), axis=2) - 4) / 16, 0, 1)[:, :, None]
    # Subtract the original matte before filtering to keep soft fur and ink edges clean.
    return np.dstack((np.clip(rgb - (1 - alpha) * bg, 0, 255 * alpha), alpha * 255))


def straight(p):
    alpha = p[:, :, 3:4]
    rgb = np.divide(
        p[:, :, :3] * 255, alpha, out=np.zeros_like(p[:, :, :3]), where=alpha > 0
    )
    return Image.fromarray(
        np.rint(np.clip(np.dstack((rgb, alpha)), 0, 255)).astype("uint8")
    )


def bake(master, mood, rig, pixel):
    ax, ay, sx, sy, beats, tempo = rig
    detail = np.exp(
        -0.5 * (((X / SIDE - ax) / 0.135) ** 2 + ((Y / SIDE - ay) / 0.15) ** 2)
    )
    body = np.exp(
        -0.5 * (((X / SIDE - 0.50) / 0.25) ** 2 + ((Y / SIDE - 0.52) / 0.24) ** 2)
    )
    feet = np.clip((0.91 - Y / SIDE) / 0.25, 0, 1)
    gain = {"idle": 0.48, "play": 1.25, "sleep": 0.10}[mood]
    frames = []
    for n in range(16):
        t = TAU * n / 16
        breath = (1 - np.cos(t)) * 0.5
        # Wind-up, stroke, then follow-through. All channels have matching loop tangents.
        swing = 0.78 * np.sin(t) + 0.22 * np.sin(beats * t)
        follow = np.sin(t - 0.53) - np.sin(-0.53)
        dx = (gain * sx * detail * swing + (X / SIDE - 0.5) * body * breath * 5) * feet
        dy = (
            gain * sy * detail * follow + body * breath * (4 if mood == "sleep" else 3)
        ) * feet
        if pixel and mood == "sleep":
            # A two-axis curl keeps adjacent pixel poses legible at the breath extrema.
            dx += 2.0 * np.sin(t) * body * feet
        interp = cv2.INTER_NEAREST if pixel else cv2.INTER_LINEAR
        frames.append(
            straight(
                cv2.remap(
                    master,
                    (X - dx).astype(np.float32),
                    (Y - dy).astype(np.float32),
                    interp,
                )
            )
        )
    duration = {
        "idle": tempo,
        "play": max(60, round(tempo * 0.64)),
        "sleep": round(tempo * 1.48),
    }[mood]
    return frames, duration


def scenery(image):
    # Sharpen luminance only, at source resolution; retain the painted palette.
    y, cb, cr = image.convert("YCbCr").split()
    y = y.filter(ImageFilter.UnsharpMask(radius=0.8, percent=42, threshold=3))
    return Image.merge("YCbCr", (y, cb, cr)).convert("RGB")


def main():
    args = argparse.ArgumentParser(description=__doc__)
    for pose in ("idle", "play", "sleep", "habitat"):
        args.add_argument(pose, type=Path)
    args.add_argument("--output", type=Path, default=Path(__file__).resolve().parent)
    a = args.parse_args()
    a.output.mkdir(parents=True, exist_ok=True)
    for mood in ("idle", "play", "sleep", "habitat"):
        with Image.open(getattr(a, mood)) as source:
            sheet = source.convert("RGB")
        for i, (name, rig) in enumerate(CAST.items()):
            original = tile(sheet, i)
            dest = a.output / f"{name}-{mood}.webp"
            if mood == "habitat":
                scenery(original).save(dest, quality=93, method=6)
                continue
            pixel = name in ("bonus", "cinder")
            frames, ms = bake(matte(original, pixel), mood, rig, pixel)
            frames[0].save(
                dest,
                save_all=True,
                append_images=frames[1:],
                duration=ms,
                loop=0,
                quality=90,
                method=4,
                minimize_size=True,
            )
            if mood == "idle":
                thumb = frames[0].resize(
                    (80, 80),
                    Image.Resampling.BOX if pixel else Image.Resampling.LANCZOS,
                )
                thumb.save(a.output / f"{name}-thumb.webp", lossless=True, method=6)
        if mood == "idle":
            for i, name in enumerate(("shelf", "lamp", "journal"), 13):
                scenery(tile(sheet, i)).save(
                    a.output / f"{name}.webp", quality=94, method=6
                )


if __name__ == "__main__":
    main()
