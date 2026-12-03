# Hex 3.7.5 Dexamphetamine

Hex made to feel native on Windows 11 and macOS + a new Appearance page.

## Windows

- Acrylic: the window, and every menu, popup and dialog in it, can be see-through to the desktop the way Windows' own apps are.
- Native window chrome, taskbar progress, notifications and jump lists, Explorer integration and an installer.
- IME, pen, touch and precision touchpad input, ConPTY terminals, and keeping the machine awake while agents, tasks or builds run.

## macOS

- Trackpad gestures with the system's own momentum, haptics on snaps and guides, rotate, Force Click and Look Up.
- Native text input (IME, dictation, emoji), a signed app bundle, notifications, Touch ID pairing, the Dock menu, Services, Quick Look, Spotlight and Handoff, and a login item that starts Hex in the background.
- Full screen shows Hex's own menu strip.

## Frame pacing

- Hex draws at each display's own rate (60, 120 or 165 Hz), drops to under 2 frames a second when idle, draws nothing while hidden, and holds a steady 30 while agents stream.
- Battery, Low Power Mode and the Mac's thermal state slow it down when they should.

## Appearance

- One Appearance page: Theme, Material (Solid, Glass, Acrylic), Motion, Display and Feel, each in one place, saying when the system overrides a choice and opening the right system setting. Old settings move over by themselves, with a backup.

## Fixes

- Emoji and accented letters draw and edit as one character.
- Hovering a tab no longer pushes the tabs after it along.
- Hex no longer keeps a Mac's display from sleeping.

# Hex 3.6.5 Dexamphetamine

Five more passes over Horizon and Hex. The numbers are measured against 3.6.0 on the same machine, see `docs/benchmarks.md`.

## Appearance

- Choose theme, mode and material independently in Settings. Solid is the default, with Fluid and Frosted Glass on all platforms and Acrylic on Windows 11 22H2 and later.
- Dawn and Dusk follow the same appearance rules. Status lines explain accessibility, power and HDR overrides and link to settings where available.
- Save your own appearance presets, or apply a built-in preset with Undo. Your earlier appearance settings and saved looks migrate automatically. Hex keeps a backup beside the settings file.
- Glass pauses during Energy Saver, Low Power Mode and serious thermal conditions. Selecting Acrylic can pause automatic HDR until the material changes.

## macOS

- Making a new file no longer crashes Hex on a Mac, with or without a folder open, and a code font that can't be loaded or an error from watching the disk no longer takes it down either.

## Faster

- A frame takes a 1/4 of the time to draw: 0.04 ms while typing (from 0.16), scrolling and in a notebook, and 0.085 ms dragging a window (from 0.23).
- Sitting idle, Hex uses half the CPU it did and about 22 MiB less private memory.
- Typing in a large C# file is steadier, 4.4 ms at the 95th percentile, from 5.5.
- The agents panel, the command palette's helpers and the embedded terminal are only loaded when first opened, and the terminal (Dusk) shows its first frame sooner.
- Language servers' updates and HIDL scripts are quicker.