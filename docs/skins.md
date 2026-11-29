# FreeSpeak skins

A skin is a plain-text file with a `.fskin` suffix. The format is a small
subset of TOML: comments, `[sections]`, and `key = value` as quoted strings,
integers, or `#RRGGBB` / `#RRGGBBAA` colors. There is no expression language
and nothing in a skin is executed.

FreeSpeak ships built-in skins in Settings → Appearance. **Dark Forest**
is the default: dark green-greys with a moss accent. The others are
**Dark**, **Light** and **Lime** (near-black with a lime accent, the
default before; a settings file that still names its old id `freespeak`
gets Dark Forest), plus the rest of the RemedyAI palettes also used by
Hearth v0.3.7 (**Neutral Dark**, **Emerald**, **Amethyst**,
**Dark Purple**, **Amber**, **Ocean**, **Deutan**, **Protan**, and
**Tritan**). Deutan, Protan, and Tritan use those plain names; they
are not titled "colorblind". You can also put files in the `skins`
folder inside your data directory, import a single `.fskin` file, or
edit one live from Settings → Appearance. Saving a change on disk
reloads the skin in an open window.

The RemedyAI palettes are copied from `desktop/src/themes.ts` in
[AhmiDarrow/RemedyAI](https://github.com/AhmiDarrow/RemedyAI)
(Apache-2.0), matching Hearth v0.3.7.

## Limits

- Skin text is at most 256 KiB and must be UTF-8.
- At most 16 assets, each at most 1 MiB.
- Asset paths must stay inside the skin folder (no `..`, no drive letters).
- Allowed assets: `png`, `jpg`, `jpeg`, `webp`, `gif`, `ttf`, `otf`.

## Sections

| Section | What it holds |
| --- | --- |
| (top level) | `name`, `author`, `based_on` (`dark`, `light`, or empty) |
| `[colors]` | Palette tokens as hex colors. Missing tokens are filled from `based_on`. |
| `[fonts]` | `ui` is the text font and `mono` the font for fingerprints, clocks and safety numbers. The defaults are `RemedySansUI` (text: Remedy Sans UI, RemedyUI's interface face, made to be easy to read) and `AhmiPrint` (numbers; its figures all have one width); FreeSpeak's own `RemedySans` and `AhmiPixel` ship too. Four more ship for people who read better with them: `Inter`, `AtkinsonHyperlegible`, `OpenDyslexic` and `JetBrainsMono`. Any other name gets the default. A font chosen in Settings → Appearance → Fonts wins over the skin's; leave it at **From the skin** to let the skin decide. |
| `[sizes]` | Font sizes, integers from 8 to 64. |
| `[spacing]` | Gaps and rounding, integers from 0 to 64. |
| `[ring]` | Sizes of the voice ring: `height` (180 to 600), `seat` (28 to 96), `rounding` (0 to 48). |
| `[widgets]` | Widget style tokens such as `button_fill = "accent"`. |
| `[assets]` | Optional files, for example `background = "bg.png"`. |

Palette tokens the default theme uses: `bg`, `panel`, `card`, `text`,
`muted`, `accent`, `accent_dim`, `danger`, `warn`, `ok`, `speaking`.

`accent_dim` is still read from older skins and is no longer drawn; the
fills for the selected and hovered thing are worked out from `card`, `accent`
and `text`.

Two more palette tokens are optional: `line` (hairlines between surfaces and
around cards) and `rail` (the narrow strip of hubs at the far left, and the
ring's own background). When a skin leaves them out, FreeSpeak works them out
from `card`, `text` and `bg`.

Size tokens: `body`, `title`, `small`. Spacing tokens: `item`, `button_x`,
`button_y`, `window`, `rounding`, `stroke`. Widget tokens: `button_style`,
`shadow`.

## Type and spacing

Text comes in six sizes, all worked out from the three size tokens: a tiny
size for small capital headings and counts (`small` − 1), `small` for help
under a control, `body` for everything you read, a heading (`body` + 2) for
names on cards, `title` for the title of a screen, and a display size
(`title` + 6) for the first-run steps. The built-in skins use 12, 13 and 18.

Gaps keep to a 4-pixel grid (4, 8, 12, 16, 24, 32, 48). The spacing tokens
are rounded to it, so `item = 10` is drawn as 12. Every button, box to type
in and row of choices is 28 pixels tall.

## Fonts

Settings → Appearance → Fonts picks the text font and the numbers font
apart from the skin. The list holds the eight shipped fonts (Remedy Sans UI,
marked as the default, first) and any `.ttf`
or `.otf` file in the `fonts` folder of the data directory. A file named
`Name-Bold.ttf` beside `Name-Regular.ttf` is used for titles; without one,
titles use the same file. The shipped fonts other than FreeSpeak's own, and
your own files, are followed by Remedy Sans UI and Remedy Sans for any character they do not
draw, so nothing turns into a box. Files and licences:
`third_party/fonts/SOURCE.txt`.

Remedy Sans UI, the default, has its own Light to Bold weights. Remedy Sans is
drawn in its Regular weight for titles as well for now; its Bold is being
refined.

A font you chose and saved stays as you chose it: the default changed from
Remedy Sans to Remedy Sans UI in the RemedyUI version, which reaches only
**From the skin** with a built-in skin (or a skin of your own that names no
font). A skin file of your own that names `RemedySans` keeps it.

## Keyboard

Tab and Shift+Tab move between controls, and Hub or Enter presses the one
in focus. While you move with the keyboard, the control in focus has a ring
in the accent colour; a click of the mouse hides the ring again.

## Shape: corners, lines, shadows and buttons

FreeSpeak is sharp by default: one near-square corner radius for every
button, box, card, row and window; one-pixel lines on whole pixels between
surfaces and round controls; and no soft shadows or glows. Each of these
comes from the skin, so a rounder or softer look is one line away.

FreeSpeak's buttons are flat plates. Under each plate is the edge of a key,
and the plate sinks onto it when pressed. A button for something that is on
or off carries a small square lamp: lit while on, an outline while off. The
same lamp marks the voice node you are in and the facts in a node's header.
The lamp is the danger colour for a state worth noticing, such as the
microphone being off.

```toml
[spacing]
rounding = 3          # the one corner radius of the app, 0 to 32 (default 3)
stroke = 1            # width of every line and edge, 1 to 4 (default 1)

[widgets]
shadow = "soft"       # shadows under menus and windows (default "none")
button_style = "flat" # no key edge; a lit toggle is filled instead
```

Leave `button_style` out for plates. A skin written for the older, rounder
look keeps it by setting `rounding = 8` and `shadow = "soft"`.

## What a skin reaches

Every colour in the app comes from the skin in use. Nothing is drawn in a
fixed colour except pictures (avatars, emoji, images people send).

## Balancing

A skin's colours are checked when it is applied, and adjusted when they would
be hard to read. The file on disk is not changed.

- `text` must reach a contrast of 7 to 1 on `bg`, `panel`, `card` and the
  fill of a button (a step lighter than `card` in a dark skin, a step darker
  than `bg` in a light one).
- `muted`, and `accent` where it is used as text, must reach 4.5 to 1.
- `danger`, `warn`, `ok` and `speaking` are marks, not text, and must reach
  3 to 1. So must the edge of an empty control, such as a switch that is off.
- Text on top of `accent` (the Send button) is `text` or `bg`, whichever
  reads better.

A colour that falls short is moved toward white or black, in steps, until it
passes. A colour that already passes is used exactly as written. The numbers
are WCAG 2 contrast ratios. All twelve built-in skins are tested against them.

## The ring

While you are in a voice node, the people in it sit around a ring above the
chat. A seat gets a `speaking` border while its member talks. Dragging a seat
up or down sets how loud that person is for you; pressing their name in the
node list opens the same control as a slider. **Hide ring** puts it away
(you stay in the node) and **Show ring** in the bar above brings it back;
Settings has the same switch.

```toml
[ring]
height = 300
seat = 56
rounding = 16
```

`rounding = 28` with `seat = 56` makes the seats round; `rounding = 0` makes
them square. When the window is short the ring takes at most half of the
node's height, and when a node is crowded the seats shrink before they touch.
While you watch a screen share the ring is drawn small beside it, without
names (hover a seat for the name). More than 16 people share a last "+N" seat; everyone is still listed by name
in the node list.

## Example

The file `docs/examples/ocean.fskin` is a complete custom skin:

```toml
# freespeak-skin 1
name = "Ocean"
author = "Example"
based_on = "dark"
[colors]
bg = "#0B1C24"
panel = "#123040"
card = "#163848"
text = "#E8F4F8"
muted = "#7FA3B0"
accent = "#3CB8A8"
accent_dim = "#1E5C58"
danger = "#C45C4A"
warn = "#C4944A"
ok = "#5CB88A"
speaking = "#5CB88A"
[fonts]
ui = "RemedySansUI"
mono = "AhmiPrint"
[sizes]
body = 14
title = 24
small = 12
[spacing]
item = 12
button_x = 16
button_y = 8
window = 18
rounding = 10
[widgets]
button_fill = "accent"
button_text = "bg"
```

Copy it to `%LOCALAPPDATA%\FreeSpeak\skins\ocean.fskin` (or
`~/.local/share/freespeak/skins/`) and choose **Ocean** in Settings > UI
(Advanced), or import the file from that same page.
