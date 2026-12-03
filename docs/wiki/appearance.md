# Appearance

You can change how FreeSpeak looks: its colours, its size, its fonts and its language. Open **Settings → Appearance** for most of this.

## Interface size

Makes everything in FreeSpeak bigger or smaller: text, buttons and pictures.

1. Open Settings → Appearance.
2. Under **Interface size**, pick a size from 80% to 150%.

The change shows at once.

You can also change the size anywhere in FreeSpeak with the keyboard:

- **Ctrl and +** makes it bigger.
- **Ctrl and −** makes it smaller.
- **Ctrl and 0** puts it back to 100%.

## A different theme for each hub

Open the **Hub menu** and choose **Theme**, or right-click its rail icon and choose **Theme for this hub**. In Appearance, pick a built-in or locally installed theme under **Theme for this hub**. For example, use Treehouse for a gaming hub and Studio for a production hub.

Choose **Follow the hub or my default** to use the hub’s suggested theme when available. Choose **Use my own theme in this hub** to always use your default there. The **Default theme** tiles set the appearance used when your default applies.

Personal theme choices are saved on this device per hub. A required hub theme takes precedence while that policy is active.

## Skins

A **skin** sets the colours and shapes of FreeSpeak. **Mecha** is the default.

To change it, open Settings → Appearance and pick a skin under **Skin**.

Built-in skins include Dark Forest, Dark, Light, Lime, Neutral Dark, Emerald, Amethyst, Dark Purple, Amber, Ocean, Deutan, Protan and Tritan.

> **Deutan**, **Protan** and **Tritan** are made for people who see some colours differently (colour-vision differences). Every built-in skin is checked so text stays easy to read.

### Your own skins

A skin is a small text file ending in `.fskin`. Nothing in a skin can run as a program.

- **Import…** adds a skin file you were given.
- **Export…** saves the current skin as a file to share.
- **Editor / preview** lets you change a skin and see the result at once. **Save to skins folder** keeps your changes.

Skin files live in the `skins` folder of your data folder. People who want to make their own can read the skin guide in the FreeSpeak repository (`docs/skins.md`).

## Fonts

Under **Fonts** you can pick two fonts:

- **Text**: the font for everything you read.
- **Numbers and fingerprints**: the font for codes, clocks and safety numbers.

Leave a font at **From the skin** to let the skin decide. The built-in skins use **Remedy Sans UI**, marked *(default)* in the list: an interface font made to be easy to read. A font you picked yourself stays picked.

FreeSpeak also comes with Remedy Sans, AhmiPrint and Ahmi Pixel, plus fonts chosen for easy reading:

- **Atkinson Hyperlegible**: made to be clear for people with low vision.
- **OpenDyslexic**: made for some people with dyslexia.
- **Inter** and **JetBrains Mono**.

To add your own, put `.ttf` or `.otf` files in the `fonts` folder of your data folder.

### Font size and sharp text

- **Font size** (in Settings → Chat) sets the size of chat text.
- **Sharp text** fits each letter to your screen's pixels using the font's own hinting, as Windows does. It is on by default. Turn it off for softer letters drawn exactly as designed.
- **Text rendering: Like Windows** (the default) follows your ClearType setting.
- **Text rendering: Subpixel** uses the red, green and blue stripes inside each pixel for three times the detail across, like ClearType. Up close you may see faint colour at letter edges; at normal distance it reads as sharper text.
- **Text rendering: Grayscale** suits screens that are rotated, or whose pixels are not in stripes (some OLED panels).

## The ring

The ring shows the people in your voice node. Turn off **Show the ring of people while I am in a voice node** to keep it hidden. You can also hide it from the ring itself with **Hide ring**.

## Reduce motion

In Settings → Chat, **Reduce motion** keeps animated pictures on their first frame. GIFs also pause when the FreeSpeak window is not in front.

## Language

1. Open Settings → General.
2. Pick a language under **Language**.

The change applies at once. English and Spanish come with FreeSpeak. More languages can be added as files in the `langs` folder of your data folder.

> Right-to-left languages, such as Arabic and Hebrew, do not display correctly yet.

## Using the keyboard

- **Tab** and **Shift + Tab** move between buttons and boxes.
- **Hub** or **Enter** presses the one in focus.

While you use the keyboard, the control in focus has a ring around it.

## Where is my data folder?

- **Windows**: `%LOCALAPPDATA%\FreeSpeak`
- **macOS**: `~/Library/Application Support/FreeSpeak`
- **Linux**: `$XDG_DATA_HOME/freespeak`, which is `~/.local/share/freespeak` unless you changed it

Settings → General shows the exact folder under **Data directory**.

## Panel layout

The navigation rail and desktop node sidebars start on the right. Use the arrow on either sidebar to move it to the other edge. FreeSpeak saves each choice on this device. You can also set both sides in Settings → Appearance → **Panel layout**.

Chat and screen sharing have left and right arrows beside their panel options. Open the options to return a panel to the theme layout or pop it out into its own window.

### Save several workspaces

In **Settings → Appearance → Panel layout**, choose **Save current layout** and give it a name. A workspace saves the rail and sidebar sides, the chat and sharing panel placements and pop-outs, the attached share viewer height, and ring visibility.

Open **Workspaces** in the navigation rail and select a name to apply that layout while staying in the current conversation. In Settings, open the options beside a saved workspace to rename it, update it from your current layout, or remove it. Workspaces are saved on this device.
