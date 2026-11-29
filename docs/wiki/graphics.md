# Graphics and performance

**Settings → Graphics** controls how FreeSpeak draws its window and how it handles screen shares. Most people never need to change anything here.

## Renderer

The **renderer** is the part of FreeSpeak that draws the window. You can choose:

- **Automatic** (recommended): uses your graphics card. If that fails, it falls back to the software renderer that comes with FreeSpeak.
- **Graphics card**: always use the graphics card.
- **Software**: draw with the processor instead. It is slower. Use it if your graphics driver is broken, or if you use FreeSpeak over a remote desktop.

A change takes effect after you **restart FreeSpeak**.

The page also shows which renderer and which graphics card FreeSpeak is using right now. This is useful if you need to ask someone for help.

> If FreeSpeak shows a blank or flickering window, choose **Software**, then close and open FreeSpeak again.

## Vertical sync

**Vertical sync** makes FreeSpeak wait for your screen to be ready before it shows a new picture. This stops "tearing", where half the window shows an old picture. It is **on** by default.

## Frame rate limit

The **Frame rate limit** sets how many times a second FreeSpeak redraws while something moves. Choose **Unlimited** (the default), **30**, **60**, **120** or **144**.

A lower limit uses less power and keeps your computer cooler. This can help on a laptop, or while you play a game.

## Hardware video decoding

**Hardware video decoding** shows screen shares you watch using your graphics card. It is **on** by default.

On Windows, this uses the graphics card through Media Foundation, a part of Windows. If the card cannot do it, FreeSpeak uses the processor instead, by itself.

Turn it off only if watched shares look wrong or do not appear.

## Screen-share encoder

When you share your screen, something has to turn the picture into a video stream. This is called **encoding**. Choose what does it:

- **The screen's own graphics card**: the card your shared screen is plugged into. Usually the best choice.
- **A specific graphics card**: pick one by name, if you have more than one.
- **Processor**: slower, but works everywhere.

If the card you picked cannot encode, FreeSpeak tries another card, then the processor.

## Share bitrate

The **bitrate** is how much data your screen share may use each second. A higher number gives a sharper picture but needs a faster connection. The host of a hub can set a lower limit, and that limit always wins.

Picture size and frame rate are chosen each time you start a share. See [Screen sharing](screen-sharing.md).

## Interface size

The size of text and buttons is in Settings → Appearance. You can also press **Ctrl and +**, **Ctrl and −** or **Ctrl and 0** anywhere. See [Appearance](appearance.md).
