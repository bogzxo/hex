# Changelog

Changes in Hex, by version.

## Next release

### Engine workspace

- **Large scenes:** scenes wider than 1,024 m are opened in cells. The tab Map in the dock shows them from above. Drag a rectangle to load that part for editing, select a cell to load or unload it, or choose Load Around Camera. Unloaded cells are displayed as simplified meshes, which are updated in the background after a change. Selecting an entity in the scene tree loads its cell. Saving a scene also prepares the simplified meshes of the changed cells for the game.
- **Inspector:** `loading` sets whether an entity is loaded always or near the camera. For `auto`, the line below names the reason, for example the script that uses the entity. Select it to open that line.
- **Areas:** the component `Area3D` adds another scene file to the open scene. The button Open Area in the Inspector opens that file on its own.
- **Profiler:** the number of loaded and waiting cells and their memory.
- **Fog in one place:** Add > Local Fog and Color has Ground Mist, Mist Over Water and Dust, made with the component `FogVolume3D`. The viewport shows the outline as a box or an ellipsoid. Shafts in the group Fog of the Environment tab sets the strength of light shafts.
- **Shadows only:** Casts shadow of a `Mesh3D` is `on`, `off` or `only`. With `only`, the mesh is hidden and still casts a shadow, for example the body of a first-person player.
- **Models are prepared ahead.** Models of a project are processed in the background as soon as they are added, so scenes open without waiting. The status bar shows how many are left.

## HexRS 5.0.1

Not yet released.

### Installation

- **Update from Hex 4:** Hex 4 is removed after the first start of Hex 5. Before, it could stay until the second start.
- **Reinstallation:** the installer keeps its options, such as the desktop shortcut, next to the settings and uses them for the next installation.

### Documentation

- The agent skills for HIDL and Horizon are shorter and more precise.

## HexRS 5.0, release 18

### Update from Hex 4

- **New program.** Hex 5.0 is written from scratch in Rust and replaces Hex 4 completely. The name in the title bar and the Start menu is new, everywhere else it is still called Hex.
- **Installation:** choose Help > Check for Updates. Hex 4 closes and 5.0 is installed. If the update can't be installed, Hex 4 opens again. Hex 4 is removed only after Hex 5.0 has started successfully.
- **Imported:** settings that still exist in 5.0, shortcuts to the program, the `hex` command and the entries in Explorer.
- **Not imported:** keyboard shortcuts, chats, sign-ins, API keys, extensions and their settings, and trusted folders. These files stay in the old folder and aren't deleted. An import of keyboard shortcuts is planned for 5.1.
- **Not available in 5.0:** Hex Link and Persistent Process.
- **Portable copies** can't update themselves. Download 5.0 separately.
- **Packages:** 5.0 is available for Windows on x64, Linux on x64 and macOS on Apple silicon.

### Projects

- Folders open as before. `.csproj` projects still run and debug.
- Games made with the C# version of Horizon run with `dotnet run`, but not in the Engine workspace.
- HIDL has a new syntax. Older `.hor` files are reported with errors, and there is no converter.
- Hex doesn't change a project when it opens it.

### Features

- **Editor:** completion, navigation, refactoring, formatting and debugging through language servers and debug adapters. Languages and Tools lists what is installed for each language and installs what is missing.
- **Command palette:** Ctrl+Shift+P searches commands, files, symbols and settings in one list.
- **Git:** staging of single changes, commit graph, stashes, branches and a merge editor with both sides above the result.
- **Tests:** failed tests are listed first, with message, line and Debug.
- **Time Travel:** step backward through a HIDL program and plot values over time.
- **Terminal:** each command is a block with status, duration and exit code. Its output can be copied, folded or run again.
- **Notebooks and CSV files** open as cells and tables.
- **Engine workspace:** build 2D and 3D games with the new Horizon engine: scenes, assets, terrain, weather, animation, profiler and publishing. It can be moved to its own window.
- **New player character** in new 3D games.
- **Agents:** Hex starts the coding agents you have installed and signed in to. Turn Off All AI Features removes them from the interface.
- **Agent skills** for HIDL and Horizon are included.

### Known issues

- Folders from strangers with a `.git` inside shouldn't be opened yet.
- Screen readers aren't supported yet.
- The installer isn't signed. Windows may show a warning.
- Linux was only tested on Ubuntu, Fedora and Arch in WSL, not on a computer with a native graphics driver.
- In WSL, publishing a game with baked light can crash. Set `WGPU_BACKEND=vulkan` before you start Hex.
- The API key for edit predictions is only kept until Hex is closed, because Hex has no secure storage for it yet. Enter it again after each start.
- In Git Bash, the first key after resizing the terminal can be lost.
