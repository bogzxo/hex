# Hacking on Hex

## Finding your way round the code

Start with the [context maps](context/architecture-map.md) for the assembly DAG, faces, invariants, and subsystem jump tables.

### Projects

- `Hex.Platform/` — engine-free module catalog (`HexModuleCatalog`), app identities, and Windows file associations.
- `Hex.Core/` — window-free models and services: settings, workspace, git, project evaluation, MCP protocol, `HexCodeIndex` harness, local AI, Link, notebooks, and tests.
- `Hex.Shell/` — shared window hosting (`HexAppHost`), residency (`HexResident`), Dawn/Dusk swapping (`HexModes`), frame/glass/appearance, and `EditorSettingsCatalog`.
- `Hex.Dawn/` — the editor (`DawnScene`, partial class split across feature folders).
- `Hex.Dusk/` — the terminal emulator mode (`DuskScene`, `Plugins/`).
- `Hex.Photos/` — the standalone picture viewer (`PhotoScene`).
- `Hex/` — the desktop executable (`Program.cs`) composing the faces.

### `Hex.Dawn/` folders

`Shell/DawnScene.cs` is where the editor starts (the constructor finds the parts of `Assets/hex/editor.hor` by name, and `editor.hor` is the skeleton that includes the parts in `Assets/hex/shell/`: the activity bar, the side bar, the tabs, the panel and the properties, each a layout of its own that opens on its own in Hex). Read `UpdateState` and `DeclareTicks` first. Every part of the class says what it is in a comment at its top.

- `Shell/` — the frame round everything, lifecycle (`DawnScene.Lifecycle.cs`), size of things (`Chrome`), menus and keys, command palette, side bar and its trees, tabs and breadcrumbs, bottom panel, status bar, views, welcome, Windows/macOS native integration, and `HexProfiler`.
- `Code/` — a file as code, completion, hints, finding, outlining, linting, AI Edit, and edit prediction.
- `Designer/` — the layout designer, canvas and pointer, handles, selection, editing and arranging, component palette (`Catalog`), inspector, and tree/layers.
- `Documents/` — open files (`HexDocument`), opening, saving and closing, backups, disk watch, and recent files.
- `Extensions/` — loading HIDL extensions and the `hex.*` runtime API, views, panels, and windows (see [extensions](extensions.md)).
- `Workspace/` — workspace folders, explorer, Solution Explorer, Quick Look, Quick Note, spring-loaded targets, trash, and background work.
- `Settings/` — `settings.hor`, the Settings window, workspace settings, themes, and looks.
- `Languages/` — LSP client glue (`HexLanguages`), language-server catalog/installer, semantic tokens, inlays, code lenses.
- `Debugging/` — DAP client glue (`HexDebugging`), breakpoints, watch/variables, disassembly, memory, threads.
- `Git/` — git source control UI, diffs, local history, Time Machine, merge conflicts.
- `Noon/` — Agentic 3-column workspace (fleet, Chat/Inbox/Changes/Plan stage, context).
- `Agents/` — Agents sidebar panel, `DawnScene.Mcp*.cs` MCP server and tools (including `McpWorkbench.Settings.cs`, `McpCode.Edits.cs`, `McpAgents.Control.cs`), harness window, edit review.
- `Notebooks/` & `Graphics/` — Jupyter `.ipynb` view/kernel UI, Markdown preview, and `GraphicsRender` (SVG/math via `Hex.Notebooks.Render`).
- `LocalAi/`, `LocalAgent/`, `LlamaCpp/` — Local AI setup window, model library/picker, and local agent runner.
- `Link/` — Hex Link UI, devices, pairing, live documents, worktrees, and chat.
- `Modules/` — `DawnModuleContributions` and `DawnModuleUi` for optional module menu/context integration.
- `Discord/`, `Tasks/`, `Terminal/`, `Tests/`, `Values/` — Rich Presence, `tasks.hor` runner/automations, terminal panel glue, Test Explorer, HIDL values/table/console.
- `Testing/` — the in-app self-test suites (`DawnScene.SelfTest*.cs`) and `--check`.

`HEX_PROFILE=20` (or any number of milliseconds) has Hex write out every tick that took longer than that with the steps
that took it, and when it's closed what every step cost altogether. See [benchmarks](benchmarks.md).

## Building

```
git clone --recursive https://github.com/bogzxo/hex
dotnet build Hex/Hex.csproj
Hex/bin/Debug/net11.0/Hex --selftest --exit --size 1600x900
```

Hex runs on Windows, Linux and macOS, with the .NET 11 SDK on each.

- **Windows** 10 1809 or later (the terminal is ConPTY). Nothing else.
- **Linux**, Wayland or X11. It draws with Vulkan, so it wants the Vulkan loader and a driver (`libvulkan1` and
  `mesa-vulkan-drivers` on Debian and Ubuntu, `vulkan-icd-loader` and your GPU's driver on Arch). Its window is SDL's,
  which comes with it. A desktop that shows apps by their `.desktop` file (GNOME, KDE) wants
  `scripts/install-desktop.sh` run once, for Hex's name and icon in its dock.
- **macOS** 11 or later, Apple silicon or Intel. Vulkan is MoltenVK, which comes with it. Shortcuts are on command
  where they're on control elsewhere, the files say Ctrl either way.

Settings are in `%AppData%\Hex` (or a `settings` folder next to Hex.exe), `~/Library/Application Support/Hex` and
`~/.config/hex`. A Dusk drop down key is Windows' own there, on Linux and macOS it's the desktop's: bind
`hex --dusk --toggle` to it in the keyboard settings.

Dusk can be the system's terminal, Terminal, System, Dusk as the default terminal, in either mode's settings. On Windows
a console program started from anywhere but a terminal (cmd from the Run box, a script double clicked) then opens in
Dusk, a tab of the Dusk that's open or a Dusk of its own. Windows passes a console on through Windows Terminal's
console host (it's the only one that hands consoles to a terminal), so Windows Terminal has to be installed, it comes
with Windows 11, but the program shows up in Dusk. It's `HKCU\Console\%%Startup` and Dusk registered as a COM server
under `HKCU\Software\Classes`, nothing needing admin, and switching it off puts back the terminal that was the default
before. On Linux it's Dusk first in `xdg-terminals.list` and GNOME's own terminal setting, and Dusk takes `-e command`
the way a desktop's terminal is asked to run something. Published ahead of time (`dotnet publish Hex/Hex.csproj -c Release
-r linux-x64`, `osx-arm64`, `win-x64`) it wants clang on Linux and the Xcode command line tools on a Mac.

The full self-test suite currently has 259 explicit suites in `DawnScene.SelfTest.cs` plus route-discovered suites such as `photos`, taking several minutes in total (plus the 30-minute `document-memory` suite unless `HEX_MEMORY_SESSION_SECONDS` is lowered). Run individual parts with `--selftest code` (a few seconds) or any combination such as `layout`, `code`, `workspace`, `extensions`, and `garbage`. A part that wants a file an earlier part makes is given a stand-in for it.

The engine is a submodule at `horizon/` (on its `development`), with the language inside it. Work on
`development`, `master` is what's released.
