# Changelog

Changes in Hex, by version.

## HexRS 5.1

Not yet released.

### Projects

- **Stacks:** Hex recognizes 55 frameworks and libraries, such as React, FastAPI, Spring Boot and Qt, from the files of a project and shows the name with it. Run and F5 use the command of the framework.
- **New Project** offers more types, grouped by language. Where packages are needed, the window shows the command and the source before the project is created. A failed download leaves no project behind.
- **Run, Test or Build:** libraries and test projects no longer offer Run. Run Task, Configure Tasks and F5 show the same commands, and only ones that exist in the project.
- **Several programs:** a folder with a server and a page starts both with one F5.
- **Arguments** for a program can be entered from the list of configurations.
- **Docker and Compose:** Run Task offers build, start, stop and logs in a folder with a `Dockerfile` or a `compose.yaml`.
- **CMake presets:** Hex configures, builds and tests with `CMakePresets.json`, which vcpkg projects need.
- **Tauri:** F5 starts the program and its page. On Windows breakpoints also stop in the page.
- **Plain web pages:** a folder with an `index.html` runs without Node.js. Hex serves it on this machine only and reloads the page when a file changes.
- **.NET:** the SDK that Hex offers follows `global.json` and the target framework. The debugger starts the file that MSBuild names, not the newest DLL.
- **ASP.NET Core:** F5 uses the address, variables and arguments of the first project profile in `launchSettings.json`, as `dotnet run` does.
- **Rust:** the program to debug comes from Cargo. Where a project has several, Hex asks once and remembers the choice.

### Python

- **One interpreter for each project folder,** shown in the status bar and used for running, debugging, tests and tools.
- FastAPI, Flask and Django servers start with their own command. Django tests run with `manage.py test` unless the project uses pytest.

### Debugging

- **Web pages:** F5 on a page starts the server, opens Chrome or Edge and stops at breakpoints in the code of the page. The browser uses a separate profile. Firefox isn't supported.
- **Java:** programs and single tests with Gradle and Maven, including Spring Boot and JavaFX. The debugger and its language server are downloaded on a click (54 MB).
- **Addresses:** the address of a running server is shown and opens with a click.

### Agents

- **Model and effort** are chosen from one searchable list: the models of all installed programs with their descriptions and effort levels, the ones used last on top, older ones behind Show Older. **Ctrl+Alt+M** opens it.
- **Default models:** a model can be the default for its program or for the current project. New chats start with it.
- A model that isn't in the list can be entered by name.
- The effort level is kept with each chat. Before, it applied to all chats.

### Markdown

- Code blocks marked `hidl` or `hor` are highlighted as in the HIDL editor: in Markdown files, the preview, chats, and hover cards.

### Language servers

- **Vue, Angular and Tailwind CSS:** completion, hover, navigation and problems in components, templates and class names. Install the servers in Languages and Tools.
- A file can have several language servers. Their completions, hovers and problems appear together.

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
