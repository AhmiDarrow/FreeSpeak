"""Rebuild the bundled hub locomotion atlases from the full-size resident art.

Each joint is a soft region of the original silhouette (percent coordinates).
It has its own reach, lift and phase. Head and torso move independently of
feet, wings, tails and carried objects. Front keys register the turn.
Run with Python, NumPy, OpenCV and Pillow. No runtime dependency on these tools.
"""

from math import cos, pi, sin
from pathlib import Path

import cv2
import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parent
CELL = 128
# Head centre, torso rise, bank (degrees), turn lift, and articulated regions.
# Regions are (x, y, radius_x, radius_y, reach, lift, phase_in_cycles).
RIG = {
    # Echo uncurls tail first, then bounds up to meet it.
    "echo": (
        (67, 37),
        3,
        10,
        8,
        [
            (20, 40, 20, 16, 1, -9, 0.30),
            (31, 70, 14, 10, 13, -8, 0),
            (76, 69, 14, 10, -15, -8, 0),
            (54, 66, 8, 11, 9, -5, 0.5),
            (79, 35, 15, 17, 2, -3, 0.25),
        ],
    ),
    # Parcel trims the left and right wing membranes around the satchel.
    "parcel": (
        (66, 28),
        3,
        -18,
        6,
        [
            (14, 31, 16, 20, 3, 12, 0),
            (86, 25, 16, 20, -2, 12, 0.14),
            (32, 81, 22, 14, -10, 6, 0.38),
            (56, 54, 14, 14, 4, 5, 0.32),
        ],
    ),
    "wick": (
        (61, 35),
        2,
        -6,
        2,
        [
            (33, 87, 13, 10, 10, -5, 0),
            (65, 86, 13, 10, -10, -5, 0.1),
            (82, 64, 12, 19, 9, -3, 0.18),
            (28, 53, 20, 14, -4, 4, 0.4),
        ],
    ),
    "smudge": (
        (52, 59),
        4,
        13,
        3,
        [
            (25, 80, 21, 10, -9, -3, 0.3),
            (72, 75, 14, 14, 6, -8, 0),
            (81, 28, 13, 23, 10, 4, 0.2),
            (43, 57, 19, 19, 2, 7, 0.4),
        ],
    ),
    "fader": (
        (57, 29),
        1,
        -7,
        2,
        [
            (35, 83, 14, 10, 9, -5, 0),
            (66, 83, 12, 11, -8, -5, 0),
            (17, 64, 12, 23, 7, -8, 0.35),
            (73, 53, 12, 12, 3, -8, 0.23),
        ],
    ),
    "bonus": (
        (50, 54),
        3,
        5,
        5,
        [
            (17, 75, 13, 15, -10, -7, 0),
            (80, 75, 13, 15, 10, -6, 0.45),
            (26, 37, 13, 16, -6, 7, 0.23),
            (69, 37, 13, 16, 6, -7, 0.23),
            (50, 21, 12, 14, 4, -4, 0.32),
        ],
    ),
    "stub": (
        (73, 30),
        2,
        14,
        4,
        [
            (68, 86, 12, 9, 10, -6, 0),
            (53, 86, 13, 10, -8, -4, 0),
            (28, 64, 21, 16, -3, -8, 0.16),
            (75, 31, 14, 18, 5, -2, 0.2),
        ],
    ),
    "dewey": (
        (70, 35),
        0,
        3,
        0,
        [
            (25, 82, 19, 10, -6, 2, 0.42),
            (55, 78, 20, 10, 6, -2, 0.14),
            (69, 57, 12, 20, 6, -3, 0),
            (68, 21, 12, 17, 6, -5, 0.08),
            (35, 54, 20, 22, -2, -2, 0.4),
        ],
    ),
    "lyra": (
        (69, 40),
        7,
        -13,
        11,
        [
            (23, 78, 23, 15, -13, 9, 0),
            (73, 64, 18, 12, 12, -9, 0.1),
            (61, 22, 13, 15, -7, 6, 0.22),
            (37, 55, 18, 12, -4, -6, 0.32),
        ],
    ),
    "hertz": (
        (51, 40),
        3,
        19,
        5,
        [
            (18, 46, 20, 20, 4, -14, 0),
            (78, 43, 19, 19, -5, -15, 0.06),
            (50, 78, 13, 13, 0, 5, 0.28),
            (51, 22, 13, 15, 4, -3, 0.32),
        ],
    ),
    "cinder": (
        (60, 35),
        1,
        -9,
        2,
        [
            (39, 75, 14, 12, 9, -5, 0),
            (64, 71, 16, 9, -9, -5, 0),
            (78, 80, 20, 12, -3, -9, 0.28),
            (76, 42, 14, 18, 6, -5, 0.18),
            (25, 45, 12, 21, -4, -6, 0.4),
        ],
    ),
    "riffle": (
        (44, 35),
        3,
        16,
        4,
        [
            (16, 52, 18, 11, 0, -12, 0.21),
            (29, 63, 14, 9, 10, -7, 0),
            (64, 58, 12, 11, -8, 6, 0.40),
            (80, 42, 15, 15, 1, -3, 0.17),
        ],
    ),
    "purl": (
        (59, 36),
        3,
        -11,
        6,
        [
            (35, 87, 13, 10, 9, -6, 0),
            (67, 87, 12, 10, -9, -6, 0),
            (43, 63, 17, 17, 5, -4, 0.25),
            (76, 42, 11, 23, 7, -5, 0.16),
            (22, 65, 13, 19, -7, 4, 0.38),
        ],
    ),
}

ORDER = [
    "bonus",
    "cinder",
    "dewey",
    "echo",
    "fader",
    "hertz",
    "lyra",
    "parcel",
    "purl",
    "riffle",
    "smudge",
    "stub",
    "wick",
]


def keyframe(key, pose):
    i = ORDER.index(key)
    x, y = i % 5 * 192, i // 5 * 192
    with Image.open(ROOT / f"roaming-{pose}-keys.webp") as sheet:
        return np.array(
            resize(sheet.crop((x, y, x + 192, y + 192)), key in ("cinder", "bonus")),
            dtype=np.float32,
        )


Y, X = np.mgrid[0:CELL, 0:CELL].astype(np.float32)


def resize(im, pixel=False):
    # Two transparent texels protect thin props from the adjacent atlas cell at 1x.
    framed = Image.new("RGBA", (CELL, CELL))
    art = im.convert("RGBA").resize(
        (CELL - 4, CELL - 4),
        Image.Resampling.NEAREST if pixel else Image.Resampling.LANCZOS,
    )
    framed.paste(art, (2, 2))
    return framed


def build(key, rig):
    head, rise, bank, lift, joints = rig
    source = keyframe(key, "contact")
    source[:, :, :3] *= source[:, :, 3:4] / 255
    masks = [
        np.exp(
            -0.5 * (((X / CELL * 100 - x) / rx) ** 2 + ((Y / CELL * 100 - y) / ry) ** 2)
        )
        for x, y, rx, ry, *_ in joints
    ]
    pixel = key in ("cinder", "bonus")

    def warp(theta):
        s, c = sin(theta), cos(theta)
        dx = np.zeros_like(X)
        dy = np.full_like(Y, -rise * (1 - c) * 0.5)
        for mask, (_, _, _, _, reach, arc, phase) in zip(masks, joints):
            phi = phase * 2 * pi
            # Hold a planted foot for a beat; let wings and carried objects follow through.
            contact = 0.14 if arc < 0 and phase < 0.2 else -0.09
            swing = sin(theta + phi) + contact * sin(2 * theta + 2 * phi)
            neutral = sin(phi) + contact * sin(2 * phi)
            dx += mask * reach * (swing - neutral) * 0.85
            dy += mask * arc * (cos(theta + phi) - cos(phi)) * 0.8
        # A small counter-motion keeps the gaze steady as the shoulders rise.
        head_mask = np.exp(
            -0.5
            * (
                ((X / CELL * 100 - head[0]) / 17) ** 2
                + ((Y / CELL * 100 - head[1]) / 16) ** 2
            )
        )
        dy += head_mask * rise * (1 - c) * 0.32
        angle = bank * (0.21 * s) * pi / 180
        xx, yy = X - CELL * 0.5, Y - CELL * 0.63
        sx = (xx * cos(angle) + yy * sin(angle)) + CELL * 0.5 - dx
        sy = -xx * sin(angle) + yy * cos(angle) + CELL * 0.63 - dy
        img = cv2.remap(
            source, sx, sy, cv2.INTER_NEAREST if pixel else cv2.INTER_LINEAR
        )
        return img

    def rgba(p):
        a = p[:, :, 3:4]
        rgb = np.divide(
            p[:, :, :3] * 255, a, out=np.zeros_like(p[:, :, :3]), where=a > 0
        )
        return Image.fromarray(
            np.clip(np.concatenate((rgb, a), axis=2), 0, 255).astype(np.uint8)
        )

    frames = [rgba(warp(i * 2 * pi / 16)) for i in range(16)]
    front = keyframe(key, "front")
    front[:, :, :3] *= front[:, :, 3:4] / 255

    # Each half-turn has a real front drawing. Register both silhouettes by
    # optical flow before compositing the in-betweens, keeping faces and props
    # coherent rather than dissolving two opposite profiles over each other.
    def gray(p):
        return cv2.cvtColor(
            np.uint8(np.clip(p[:, :, :3] + (1 - p[:, :, 3:4] / 255) * 32, 0, 255)),
            cv2.COLOR_RGB2GRAY,
        )

    def flow(a, b):
        solver = cv2.DISOpticalFlow_create(cv2.DISOPTICAL_FLOW_PRESET_MEDIUM)
        solver.setFinestScale(0)
        return solver.calc(gray(a), gray(b), None)

    def inbetween(a, b, ab, ba, t):
        sample = cv2.INTER_NEAREST if pixel else cv2.INTER_LINEAR
        first = cv2.remap(a, X + ba[:, :, 0] * t, Y + ba[:, :, 1] * t, sample)
        last = cv2.remap(
            b, X + ab[:, :, 0] * (1 - t), Y + ab[:, :, 1] * (1 - t), cv2.INTER_LINEAR
        )
        mix = t * t * (3 - 2 * t)
        result = first * (1 - mix) + last * mix
        # Suppress a faint duplicate tip when a long quill, sword or beak
        # disoccludes faster than the optical registration can follow.
        opacity = result[:, :, 3:4] / 255
        result *= np.clip(opacity / 0.30, 0, 1)
        return result

    for facing in (False, True):
        side = source[:, ::-1].copy() if facing else source
        ab, ba = flow(side, front), flow(front, side)
        for i in range(8):
            t = (7 - i if facing else i) / 7
            # Anticipation and recovery have different rhythms for heavy and
            # light residents. Two matching central keys give the gaze a beat.
            t = t * t * (3 - 2 * t)
            turned = inbetween(side, front, ab, ba, t)
            tilt = sin(pi * t) * (-1 if facing else 1)
            M = cv2.getRotationMatrix2D(
                (CELL * 0.5, CELL * 0.70), bank * 0.38 * tilt, 1.0
            )
            M[1, 2] -= lift * 0.42 * abs(tilt)
            turned = cv2.warpAffine(
                turned,
                M,
                (CELL, CELL),
                flags=cv2.INTER_NEAREST if pixel else cv2.INTER_LINEAR,
            )
            frames.append(rgba(turned))
    for pose in ("idle", "play", "sleep"):
        with Image.open(ROOT / f"{key}-{pose}.webp") as clip:
            for i in range(8):
                clip.seek(i * clip.n_frames // 8)
                frames.append(resize(clip, pixel))
    # The greeting moves a signature prop or limb; listening turns a different
    # landmark toward the sound. Offsets are baked, so playback only selects a cell.
    # Each cue specifies centre (%), radius, travel (pixels) and secondary beats.
    cues = {
        "echo": (
            (76, 49, 23, 8, -9, 2),
            (40, 25, 18, -6, -8, 2),
        ),  # tail wave / ear flick
        "parcel": (
            (21, 35, 22, 4, -12, 1),
            (73, 39, 20, 5, -5, 1),
        ),  # wing salute / bank
        "wick": (
            (77, 69, 20, 9, -8, 1),
            (53, 29, 18, 6, 3, 1),
        ),  # lantern swing / cap tilt
        "smudge": (
            (74, 29, 23, 10, -5, 2),
            (64, 42, 24, -8, 3, 1),
        ),  # quill flourish / poised nib
        "fader": (
            (73, 62, 18, 2, -10, 1),
            (40, 26, 20, -5, -5, 2),
        ),  # lift console / listen on beat
        "bonus": (
            (49, 26, 22, 1, -10, 2),
            (29, 44, 16, -8, 4, 2),
        ),  # token toss / claw taps
        "stub": (
            (35, 62, 24, -5, -10, 1),
            (69, 31, 18, 7, 4, 2),
        ),  # wing stamp / paper peck
        "dewey": (
            (65, 33, 18, 3, -9, 1),
            (70, 24, 17, -6, -6, 1),
        ),  # stretch / feeler sweep
        "lyra": ((38, 70, 25, -9, -10, 1), (49, 24, 20, 7, -7, 2)),  # kick / ear swivel
        "hertz": (
            (75, 64, 24, 6, -13, 2),
            (51, 26, 20, 8, -3, 2),
        ),  # wing fan / antenna scan
        "cinder": (
            (74, 36, 22, 8, -7, 1),
            (55, 38, 20, 4, -4, 1),
        ),  # toast salute / lean closer
        "riffle": (
            (52, 60, 22, 0, -9, 1),
            (49, 37, 20, -6, 3, 2),
        ),  # offer pebble / head bob
        "purl": (
            (73, 47, 18, 6, -10, 1),
            (39, 62, 22, -4, 6, 1),
        ),  # sword salute / lower shield
    }

    def gesture(image, cue, t, strength=1.0):
        x, y, r, dx, dy, beats = cue
        mask = np.exp(
            -0.5 * (((X / CELL * 100 - x) / r) ** 2 + ((Y / CELL * 100 - y) / r) ** 2)
        )
        travel = (
            sin(pi * t) ** 2 * (0.7 + 0.3 * cos((beats - 1) * 4 * pi * t)) * strength
        )
        # A small delayed return makes the signature limb settle after the head.
        trailing = sin(pi * t) ** 2 * sin(2 * pi * t) * 0.14 * strength
        return cv2.remap(
            image,
            X - mask * dx * (travel + trailing),
            Y - mask * dy * (travel - trailing),
            cv2.INTER_NEAREST if pixel else cv2.INTER_LINEAR,
        )

    greeting, listening = cues[key]
    for i in range(8):
        # Quiet, occasional movement superimposed on each resident's original idle.
        idle = np.array(frames[32 + i], dtype=np.float32)
        idle[:, :, :3] *= idle[:, :, 3:4] / 255
        frames[32 + i] = rgba(gesture(idle, listening, i / 8, 0.48))
    for cue in (greeting, listening):
        for i in range(8):
            frames.append(rgba(gesture(front, cue, i / 7)))
    sheet = Image.new("RGBA", (CELL * 8, CELL * 9))
    for i, frame in enumerate(frames):
        sheet.paste(frame, (i % 8 * CELL, i // 8 * CELL))
    sheet.save(ROOT / f"{key}-motion.webp", quality=94, method=4, exact=True)


if __name__ == "__main__":
    for key, rig in RIG.items():
        build(key, rig)
