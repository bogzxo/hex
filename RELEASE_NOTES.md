# Hex 4.0.9 Adderall

Fluid Apple-style motion across the editor, crisp pixel-aligned smooth scrolling with zero text aliasing, single-bounce macOS overscroll, and manifest-driven modular loading.

## Smooth Motion & Crisp Code Scrolling

- Unified screen-pixel rounding in `UIInBetween` and single-pass baseline snapping with screen/texel glyph cropping in `UIDrawList` eliminate line warbling, edge popping, and sub-pixel shimmer during smooth scrolling.
- Snapped `CodeEditor` line heights and scroll targets to screen pixels and tightened scroll settling so smooth scrolls land cleanly without stalling on the final pixel.
- Brought SDF (`FIELD_FLAG`) text into visual parity with rasterized glyphs via luminance-aware `glyphInk` gamma and wider anti-aliasing, and removed unnecessary scale kicks on button hover, dialogs, and startup opening so text stays razor-sharp through every animation.
- Recalibrated springs, hovers, drawers, window panels, popups, scrollbar fades, Dawn panel drops, and the Activity Dock pill for fluid, critically damped motion.
- Fixed macOS overscroll multi-respringing by absorbing trailing native momentum events after a boundary bounce or pull-release and extending the fallback glide handoff window.

## Independent Modular Architecture

- Added manifest-driven module discovery (`module.json`, ABI `hex-module-v1`) and isolated dynamic loading via `HexManagedModuleLoader` so optional `Hex.Module.*` libraries ship, load, enable, and disable independently without touching `Hex.exe`.
- Added `ModulePackageInstaller` with SHA-256 verification, side-by-side versioned staging, atomic version switching, rollback, and clean uninstall.
- Added `--modules`, `--enable-module <id>`, and `--disable-module <id>` CLI flags, lazy on-demand host activation, and deferred non-critical startup work so disabled modules add zero startup cost.

# Hex 4.0.2 Adderall

Screenshot tools for Local AI vision models and automatic recovery for Ollama-merged Qwen3.5 vision GGUFs in llama.cpp.

## Vision Screenshot Tools

- Vision-capable Local AI models (llama.cpp models with a loaded `mmproj` vision projector, Ollama vision models, and vision-capable OpenAI-compatible/linked models) now receive `hex_screenshot`, `hex_game_screenshot`, and `hex_debug_screenshot` as read-only tools in both Write and Ask modes.
- Hex's Local agent MCP client now extracts returned MCP `image` blocks alongside text and forwards screenshots into the model's conversation (after contiguous `tool` responses) so local vision models can take and inspect screenshots directly.

## llama.cpp Qwen3.5 Abliterated Vision Fix

- Detected Ollama-merged Qwen3.5 GGUFs (3-element `qwen35.rope.dimension_sections`, such as `Qwen3.5-9B-abliterated-vision-Q4_K_M.gguf`) as incompatible with `llama.cpp`, excluding them from `llama-server` presets, disabling `llama.cpp` role assignment with a warning, and automatically invalidating stale `gguf-cache.json` entries written by earlier Hex versions.
- Auto-healed existing `llama.cpp` settings and saved chats referencing `qwen3.5-9b-abliterated-vision` to use the standard `Qwen3.5-9B-abliterated-Q4_K_M.gguf` paired with `mmproj-Qwen3.5-9B-F16.gguf` for full `llama.cpp` vision support.
- Updated the Hugging Face installer to skip Ollama-only merged `*-vision-*` GGUFs when a standard GGUF + `mmproj` pair is available.

# Hex 4.0.1 Adderall

Multimodal vision for Local AI models, a Hugging Face URL model installer, Ollama pull, and moving llama.cpp and models to custom folders.

## Local AI Vision

- Pasted and attached images in the Agents panel now flow end-to-end into Local agent models: OpenAI/llama.cpp `image_url` content blocks and Ollama `images` payloads, with compact path-backed session persistence and clear errors when a model lacks a vision projector.
- Automatic `mmproj*.gguf` vision projector discovery, collision-free naming, GGUF vision metadata detection, and `--mmproj` / `mmproj = ...` wiring for both single-model and routed `--models-preset` `llama-server` runs.
- Qwen3.5 9B now includes its vision projector (`mmproj-Qwen3.5-9B-F16.gguf`) with a one-click projector download for existing installs.

## Hugging Face Installer & Models

- Paste any Hugging Face model URL, `owner/repo`, or `ollama run` command in **Local AI → Models** to inspect available GGUF quantizations, paired vision projectors, and Ollama tags and install or pull them directly with live progress.
- Native Ollama `/api/pull` streaming with progress inside Hex's Work panel.
- Added native catalog and preset support for **Qwen3.5 9B Abliterated** (text & vision, GGUF + Ollama), **Qwythos 9B Claude Mythos 5 (1M)** (vision + 1M context, GGUF + Ollama), and **Mellum2.1 12B-A2.5B Instruct** alongside Mellum2.1 Thinking.

## Custom Folders for llama.cpp & Models

- Move your `llama.cpp` install folder, your entire models folder, or an individual GGUF model (along with its split parts and vision projector) to any custom folder or drive from **Local AI → Engine** and **Local AI → Models**, pausing and resuming `llama-server` and rewriting settings, roles, and presets automatically.

# Hex 4.0.0 Adderall

Hex in modules, a Horizon game running inside the editor, and one look across all of it.

## Modules

- The Horizon Engine tools, the UI Designer, Notebooks, Graphics, Hex Photos, Agentic, Local AI and Hex Link are modules now, each switched on or off in Settings. They live in their own repository, `hex-modules`.

## Game Preview

- A Horizon game plays in a tab of the editor: Play, pause, step a frame, time scale, aspect and gizmos along the top.
- Hierarchy, Inspector, Profiler & Tools and Assets beside it, live from the running game. Pick an entity to see and change its values.
- C# hot reload on save, and the debugger attaches to the game from the same Play button.
- A game built with a Horizon engine from before the preview is stopped with the reason said, rather than left starting for ever in a window of its own.

## Docking

- The preview's panes dock to any side, stack as tabs, float as windows of their own and go into Hex's side bars and bottom drawer. The layout is kept between runs.

## One look

- Panes, tabs, toolbars, chips, notices and splitters are drawn from the same skin in every module, in Solid, Glass and Acrylic, light and dark, and square in the Visual Studio theme.
- A layout has the same toolbar in its designer and in its code, and Play in either plays the layout.

# Hex 3.7.6 Dexamphetamine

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