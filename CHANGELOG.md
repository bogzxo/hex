# Changelog

Changes in Hex, by version.

## HexRS 5.5.0

### Graphics on Mac

- Hex, Play and exported games use Horizon's native Metal renderer. Browser exports keep WebGPU.
- Open **Quality → Viewport Renderer** to change the editor's presets independently of the game. The **Camera** tab includes optional late mouse look while you hold the right mouse button.
- Press **F2** in a game to preview and save graphics settings for each preset. Unavailable settings explain which features the device needs.
- Choose MetalFX spatial, temporal or denoised upscaling when supported. Experimental frame interpolation uses two consecutive game frames and a separate HUD on compatible devices with macOS 26 or later. It starts off.
- Use Bend contact shadows for foliage. Ray-traced reflections, local and directional shadows, and ambient occlusion require hardware support. Screen reflections, shadow maps and light probes remain available.
- The player now limits lighting work when presentation falls behind. This reduces stutter around the last pickup and gate in the sample project. Changes in light can take longer to settle on a busy GPU.

### Worlds and samples

- Streaming terrain keeps its contact with the player as tiles change. The renderer prepares large forest buffers in the background and stabilizes fog history as the frame rate changes.
- Roofs shelter interiors from rain and outdoor mist. The updated Bistro project starts on the cobblestones and has working double doors with breakable panes. The camera follows the player through the entrance.
- The Bistro and Forest projects are separate downloads for this Mac preview. Existing projects keep their own scenes and assets.

## HexRS 5.2.2

### Projects and exports

- **Publishing a large 3D game several times** in one session no longer fails with `os error 24` on macOS. The files and the memory of a publish are freed when it ends, also when it was stopped.
- **Scenes with thousands of models** no longer keep a file open for each model.
- **macOS and Linux:** Hex, its installer and the games made with it can have up to 10,240 files open at the same time. This leaves more room for large projects.
- **A folder that can't be read** no longer unloads the project. It stays open with its files, tabs and solution, and Hex reads the folder again shortly after.

### Engine

- **Floor Plan:** a press just below the top edge of a wall moves the wall from every camera angle. Before, it could select the wall instead.

## HexRS 5.2

### Projects

- **3D projects made with 5.1:** the hair file of the character has a new version. Until it is replaced, the character shows its simple hair, and Problems names the file. Copy `models/figure.groom` from a new 3D project over the one in your project. Hex doesn't replace it by itself.
- **`Fence3D` is now `PathMesh3D`**, and `FenceSide3D` is `PathSide3D`. Scenes with the old name aren't loaded, and Convert All in Project doesn't rename it. Replace both names in the scenes, prefabs and scripts of the project.
- **Convert All in Project** rewrites the old fields of `Material3D` in all scenes, prefabs and scripts. It is offered when a game can't start because of them, in Problems and as a command, and it lists the files before it changes them. One Undo takes it back.
- **Painted edits of generated landscapes** made with 5.1 have an older format and aren't loaded. Hex names the files and doesn't change them. Paint these places again.
- **Full screen:** the project settings have a switch that starts a game in full screen.
- **Soft motion** of animated characters can be turned off in the project settings.

### Installation and updates

- **macOS and Linux** have the installer that Windows has. It installs the modules you select and later updates, and it replaces a Hex 5.1 that was installed from the archive on Linux.
- **New module:** Bistro Sample. An update doesn't add it. Select it in the installer. It is always downloaded and isn't part of the offline installer.
- **Forest Sample** is available on macOS and Linux too.

### Materials

- **Material files** (`*.material.hor`) appear in the assets and can be based on another material. A `Material3D` uses one with `material: "materials/brick.material.hor"` and overrides single fields.
- **Material Editor:** double-click a material in Assets or the Inspector to open its preview. Create variants, edit wear effects, and inspect garments that use the material. **Open as Text** opens a material with a parse error in the code editor.
- **Inspector:** the fields of `Material3D` are in groups: textures, displacement, emission, coat, glass, detail, layer, fabric, sheer, skin, brushed metal and weather.
- **Separate textures** for occlusion, roughness, metallic and height. Export packs them into one.

### Paths

- **Road materials** draw road surfaces and their junctions. Pick a surface, a junction material and a terrain layer in the Path panel.
- **Along Path** lays several models on the same path. Repeat places instances, Bend bends the model around turns, and control point models can place poles.
- **Cables, ropes and pipes** follow a path with editable radius, sag, spacing and material.

### Terrain

- **Edit layers** hold height changes on top of the terrain. Show, hide, lock, duplicate or remove a layer, or change its strength.
- **Height maps** can be imported as a layer from EXR, PNG or RAW files, with a preview of the area. Terrain can be exported as EXR in meters.
- **Erosion:** thermal erosion moves loose rock down steep slopes. Apply to Whole Terrain works in the background and can be canceled.
- **Streamed landscapes** can be painted in the viewport, across the borders of their cells.

### Growth

- **Growth** paints moss, lichen, ivy and grass on models. The strokes are stored in a file, and the model isn't changed.

### Characters and clothes

- **Garments** (`*.garment.hor`) appear in the assets, and the viewport shows figures with the `Garment3D` components they wear. Export includes the models and materials of the garments that scenes and scripts use.
- **Edit Character** replaces **Edit Rig** in the inspector of a `Mesh3D`. The Character Editor has a page for the rig and one for the outfit: try garments on, edit their slot, material and support, detect which parts of the body they cover, and apply the outfit to the selected entity.
- **Layers** set which garment is worn over another one. The Outfit page warns when two garments of one layer cover the same part of the body. **Save as Outfit** stores a combination in a file.
- **Hair** in the Character Editor edits the groom with Comb, Cut, Grow, Thicken, Thin Out, Clump, Wave, Frizz and Smooth. Keys 1 through 8 select the brushes, **P** draws a Parting Line and **T** places a Hair Tie. Keep length controls whether the guides can stretch. Regions, Handles and History support local edits. Drop a reference image beside the head and use Compare to preview the last saved groom.

### Buildings

- **Cut Region** removes a sphere, box or stroke from a model or block. Choose whether the pieces vanish or become settled rubble. Each apply writes a new model in `ruins/` and takes one Undo to reverse. Agents use `cut_region` in `scene_edit`.
- **Follow Bricks** in the same panel makes the edge of a cut and its rubble follow the courses of a brick wall.
- **Ruin** in the context menu damages a building with the presets Worn, Damaged, Ruin and Remains, and can add moss and plants. The preview changes nothing in the scene.
- **Floor Plan** draws a closed outline and interior walls. Add doors and windows to selected walls, choose a roof and see room areas in the Inspector.
- **Edit Shape** converts a block or floor plan to polygons with Move, Extrude, Inset, Bevel, Cut and Delete. Changes write reusable shape files and can be undone from the scene.
- **Replace with Art** fits a model or prefab to a block. **Restore Blocks** brings back the original geometry.
- **Building Kit** places prefabs with matching connections. Press R to turn a piece by 90 degrees, or drag to place a row or area.

### 3D scene editing

- **Arrange** can replace selected entities with a model or prefab while preserving their transforms. **Drop** settles selected objects together and records their final positions in one Undo step. **Isolate** keeps the lighting and terrain while hiding objects outside the selection.
- **Ruler** measures one segment or a chain in meters. The camera menu saves up to nine views per scene. **Selection Sets** recall groups of entities, and `uses:asset` searches the scene tree for authored references.
- The viewport shows editable light and spatial sound ranges and can preview the navigation mesh or test a route. **Audio Area 3D** plays a sound within a box or ellipsoid with a configurable fade and reverb.

### Databases

- **SQLite files** (`.db`, `.sqlite`, `.sqlite3`, `.db3`) open as a list of tables and views with their rows. Hex only reads them here.
- **PostgreSQL:** `Database: Connect...` lists the servers named in `.env`, `appsettings.json`, `application.properties`, `application.yml` and `compose.yaml`, and takes any other address. Hex connects only after **Connect**. Encryption with a verified certificate is the default for servers on other computers.
- **Passwords** are typed beside the server if the project doesn't name one. If you save one, it is stored in Windows Credential Manager, the macOS Keychain or the Secret Service on Linux, never in a file.
- **SQL:** Ctrl+Enter in a `.sql` file runs the statement at the cursor, or the selected ones. The rows appear below the editor, 500 at a time. Errors are marked at their place in the file.
- **Completion** in `.sql` files offers the tables and columns of the connected database.
- **Allow Changes** is off for each new connection. SQLite files are then opened for reading only, and PostgreSQL runs each statement in a read-only transaction. With it on, Hex asks before `DELETE` or `UPDATE` without `WHERE` and before `TRUNCATE` and `DROP`.
- **Agents** can read a database after you allow it. For a server on another computer Hex asks for each query. These queries only read.

## HexRS 5.1.1

### Projects

- **New Project** offers HIDL Web Server and HTML with Tailwind. Creating a project with the skills for agents takes a few seconds instead of up to a minute on a busy disk.

### Engine workspace

- **Films** wait until light probes and shader pipelines are ready, however long that takes, as long as they make progress.
- **Strands of hair** are there from the first frame of a film or game. Figures that enter a film later load their hair before the next frame. Before, a game could wait 10 seconds longer on the loading screen and then show hair cards.

### Extensions

- **Snippets:** the command of the extension is now called Insert Extension Snippet in the Command Palette.

### Updates

- **macOS and Linux:** Hex can open the installer for a newer version when the signed list of updates names one.

## HexRS 5.1

### Updates

- **Every third start** checks for updates, and once a day if Hex stays open. Before, it was once a day. A failed check is repeated at the next start.
- **Settings** has switches for the check and for downloading updates automatically.
- **macOS and Linux:** Hex shows when a new version is available and opens the download page. Updates aren't installed automatically there.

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

- **HIDL desktop apps:** F5 opens the window of the app with the debugger attached. Before, the app ended with "No window available" and Hex reported a missing library file.
- **Engine workspace:** F5 also starts a program that is not a game while the Engine workspace is open.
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
- **Formulas:** Markdown pages draw LaTeX between `$` or `$$` and in `math` code blocks. The rules for dollar signs are those of GitHub. The context menu copies the LaTeX source. An invalid formula shows its source, the error and a link to the line.

### Notebooks

- Saving changes only the cells that were edited or run. All other bytes of the file are kept, including indentation, key order, line endings and unknown fields. Before, the whole file was reformatted.
- Output with a progress bar is no longer inserted into the code of its cell when the notebook is opened.
- The code of a notebook is highlighted in the language of its kernel, and Explorer selects the open notebook.

### Language servers

- **Vue, Angular and Tailwind CSS:** completion, hover, navigation and problems in components, templates and class names. Install the servers in Languages and Tools.
- A file can have several language servers. Their completions, hovers and problems appear together.

### Settings

- **Settings** without an effect are removed (57).

### Engine workspace

- **Large scenes:** scenes wider than 1,024 m are opened in cells. The tab Map in the dock shows them from above. Drag a rectangle to load that part for editing, select a cell to load or unload it, or choose Load Around Camera. Unloaded cells are displayed as simplified meshes, which are updated in the background after a change. Selecting an entity in the scene tree loads its cell. Saving a scene also prepares the simplified meshes of the changed cells for the game.
- **Add menu:** commands are first, entities are in groups with a search. New entities stand on the ground in front of the camera.
- **Copy and paste:** entities are copied as text, also between scenes. Arrange > Array makes copies in a line, a circle or mirrored, and Arrange > Mirror flips the selection.
- **Scatter:** places many models or prefabs at random in a painted area, along a path or river, or around an entity or lake. The panel sets number, distance, scale, spacing, tilt and seed, and can change the group at any time.
- **Roads and fences:** a road along a path levels and paints the terrain below it. A fence repeats a model along the path, on one side or on both.
- **Terrain:** landforms, ramps, terraces and erosion as brushes or for the whole terrain, height maps with 16 bits in PNG and RAW files, openings, and layers by slope and height.
- **Biomes:** the panel names the models that the project lacks. Copy Models to Project adds those of the module Forest Sample, all under CC0 1.0.
- **Save as Prefab** links the original entity to the new prefab.
- **Step** runs one tick immediately. Before, it took two seconds, and Continue within that time left the game paused.
- **Agents** have all of these tools. All changes of one request are one undo step.
- **Inspector:** `loading` sets whether an entity is loaded always or near the camera. For `auto`, the line below names the reason, for example the script that uses the entity. Select it to open that line.
- **Areas:** the component `Area3D` adds another scene file to the open scene. The button Open Area in the Inspector opens that file on its own.
- **Profiler:** the number of loaded and waiting cells and their memory.
- **Break:** right-click a model or block and select Break. Cut shows the chunks with pattern, center, interior and anchored chunks, and Explode moves them apart. A model with holes shows the number of open edges and the button Repair. Simulate hits, drops or blasts a copy in its own physics world without changing the scene. Bake writes the chunks to a `.chunks.glb` file, so the game cuts nothing, or the rubble of the simulation to a static mesh. Agents have the same steps in `scene_edit`.
- **Strands of hair:** the character of a new 3D project has the component `Hair3D`, which draws its hair as up to 30,000 strands. Colors, thickness, density and gloss are in the Inspector, and the color has the presets Black, Dark Brown, Brown, Dirty Blonde, Blonde, Red and Gray. A preset sets the fields, which can be edited afterwards. With the quality `performance`, in browsers and beyond about 30 m, the hair cards are drawn. Add it to another figure from Characters in the Add menu, together with a `.groom` file.
- **Fog in one place:** Add > Local Fog and Color has Ground Mist, Mist Over Water and Dust, made with the component `FogVolume3D`. The viewport shows the outline as a box or an ellipsoid. Shafts in the group Fog of the Environment tab sets the strength of light shafts.
- **Shadows only:** Casts shadow of a `Mesh3D` is `on`, `off` or `only`. With `only`, the mesh is hidden and still casts a shadow, for example the body of a first-person player.
- **Models are prepared ahead.** Models of a project are processed in the background as soon as they are added, so scenes open without waiting. The status bar shows how many are left.

## HexRS 5.0.1

### Installation

- **Update from Hex 4:** Hex 4 is removed after the first start of Hex 5. Before, it could stay until the second start.
- **Installed apps:** Windows shows the new version there after an update. Before, it showed the previous one.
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
