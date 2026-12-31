# Getting Started with Hex

Press **Ctrl+Shift+P** to open the command palette (commands, files, symbols, settings, text, and shortcuts). Open settings with `Preferences: Open Settings` (**Ctrl+,**). On macOS, use **Cmd** in place of **Ctrl**.

## Start Screen

With no file open, the start screen displays recent projects (the largest card shows the last project's scene or edited lines). Use arrow keys and **Enter** (or click) to open a project. **Remove from Recent** (context menu or **Delete**) removes the card, thumbnail, and cached summary without touching project files on disk.

With no recent projects, suggestion cards appear (the first opens a sample game demonstrating live parameter editing). Create, open, clone, and starter-step commands appear on the left; right-click starter steps to hide them.

## Workspaces

Switch workspaces from the top bar; all four share the active project:

| Workspace | Purpose |
|---|---|
| **Code** | Edit code, scenes as text, and layouts |
| **Engine** | Edit 2D/3D scenes and prefabs; play and inspect the game |
| **Agentic** | Run AI coding and gameplay agents |
| **Terminal** | Full-window terminals |

Saving a script in **Code** hot-reloads the running game in **Engine**. On compile errors, the previous script keeps running and diagnostics appear in **Problems**. In **Code**, **Preview** at the right of the tab bar opens a side-by-side 2D/3D scene preview (off by default, remembered per project).

### 3D scene tools

- Use **Arrange** in the Inspector to replace selected objects, drop them onto their surroundings, isolate them, or save the selection. **Replace** reports any overrides it could not carry over. The scene tree opens **Selection Sets** and accepts searches such as `uses:"models/street lamp.glb"`.
- Choose **Ruler** in the viewport toolbar and click two surface points. Shift-click adds a segment. Escape clears the measurement and a second Escape closes the ruler.
- Open the viewport camera menu to save, recall, rename, or delete a view. Views and selection sets are saved with the project in `.hex/viewport.json`.
- In the viewport display menu, enable **Navigation Mesh** to inspect walkable ground. Enable **Test Navigation Path** and click a start and destination. Select a local light, spatial sound, or Audio Area 3D to see and edit its range in the viewport.

| Shortcut | 3D viewport action |
|---|---|
| `Shift+H` | Toggle Isolate |
| `1`–`9` | Recall a saved view |
| `Shift+1`–`Shift+9` | Save the current view in that slot |
| `G` | Cycle grid snap sizes |

## Navigation

### Search and symbols

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+P` | Search commands, symbols, files, settings, and text |
| `Ctrl+P` | Search with files first |
| `Ctrl+T` | Search files and symbols |
| `Ctrl+G` | Go to line |
| `Ctrl+Shift+.` | Go to symbol in current file |
| `F12` / `Ctrl+click` | Go to definition (on a definition, lists references; `Ctrl+click` also opens URLs and Markdown links) |
| `Shift+F12` | Find all references |
| `F7` / `Shift+F7` | Next/previous reference in file (also toggles HIDL heatmap, Markdown preview, CSV table, and layout code/both/design modes) |

Palette prefixes filter results: `>` commands, `@` file symbols, `#` project symbols, `:` line number, `?` prefix help, `=` calculator (`= 6 * 7`, **Enter** copies result). Use **Ctrl+Enter** to open to the side and **Ctrl+Up**/**Ctrl+Down** to jump between result groups.

### History and layout

| Shortcut | Action |
|---|---|
| `Alt+Left` / `Alt+Right` | Navigate back / forward |
| `Ctrl+K Ctrl+Q` | Go to last edit (repeat for earlier edits) |
| `Ctrl+Alt+Left` / `Ctrl+Alt+Right` | Move by subword (`oneTwo`, `one_two`) |
| `Ctrl+Tab` | Switch to last used tab |
| `Ctrl+Shift+E` | Focus Explorer |
| `F6` | Cycle focus (editor, panel, sidebar) |
| `Ctrl+1` | Focus editor |

- `File: Open Recent...` lists recent folders and files. **Ctrl+K F** closes the folder while keeping unsaved files open.
- `Git: Clone Repository...` clones a URL or GitHub `owner/name` in the background (progress in the status bar, notification offers to open).

## Windows

- **Ctrl+Shift+N** opens an empty window; `File: Open Folder in New Window...` opens a folder in a new window. Startup restores the first window (or the surviving window if the first was closed first).
- **Ctrl+F11** (or the button next to **Engine**, or dragging **Engine** out) detaches the Engine workspace to a separate window on the same instance (right-click to pick a display). Saved scripts hot-reload across windows, clicking an error opens Code, and breakpoints pause while keeping the game visible. Press **Ctrl+F11**, click **Dock in Hex**, or close the window to re-dock without losing unsaved edits; window position is remembered per project.
- **F11** toggles full screen (**Shift+Alt+Enter** while debugging, since **F11** is Step Into).

## Find and Replace

| Shortcut | Action |
|---|---|
| `Ctrl+F` / `Ctrl+H` | Find / replace in current file |
| `Ctrl+Shift+F` / `Ctrl+Shift+H` | Find / replace across project |
| `Alt+O` | Restrict search to open files |
| `Up` / `Down` | Cycle search history in the search box |
| `F3` | Next match in file |
| `F4` / `Shift+F4` | Next / previous match across files |
| `Alt+Enter` | Select all matches with multiple cursors |

- The `...` button toggles include/exclude file filters.
- In regex mode, `\n` matches line breaks in search and replacement (pasting multiline text converts automatically). Replacements support `$1` capture groups and case transforms (`\u$1`, `\U$1`, `\l$1`, `\L$1`).
- Files over 4 MB are skipped by default; click **Search These Files** below the results to include them.

## Editing

### Refactoring and cursors

| Shortcut | Action |
|---|---|
| `Ctrl+Space` | Trigger autocomplete |
| `Ctrl+.` | Show quick fixes |
| `F2` | Rename symbol |
| `Shift+Alt+F` | Format document |
| `Shift+Alt+O` | Organize and prune imports |
| `Alt+Up` / `Alt+Down` | Move line up / down |
| `Ctrl+Alt+Up` / `Ctrl+Alt+Down` | Add cursor above / below |
| `Shift+Alt+drag` / `Ctrl+Shift+Alt+arrows` | Column selection |

### Folding and splits

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+[` / `Ctrl+Shift+]` | Fold / unfold |
| `Ctrl+K Ctrl+0` / `Ctrl+K Ctrl+J` | Fold / unfold all |
| `Ctrl+K Ctrl+-` / `Ctrl+K Ctrl+=` | Fold / unfold all except current region |
| `Ctrl+K Ctrl+8` / `Ctrl+K Ctrl+9` | Fold / unfold `#region` blocks |
| `Ctrl+K Ctrl+,` | Fold selection |
| `Ctrl+\` / `Ctrl+K Ctrl+\` | Split editor right / down |

- **Snippets:** `Snippets: Surround with Snippet...` wraps selected lines (VS Code snippet format; `$TM_SELECTED_TEXT` wraps selections). Customize via `Snippets: Configure Snippets for This Language`. Snippets and completions work across multiple cursors.
- **Column selection:** `Edit: Toggle Column Selection Mode` enables drag column selection (click the status-bar indicator to disable).
- **Multi-file rename:** `F2` (and Explorer file rename/move) opens modified closed files as unsaved tabs; a notification offers **Undo** to revert the entire rename.
- **Markdown links:** pasting a URL over selected text creates a Markdown link.
- **Diagnostics:** **Ctrl+Shift+M** opens **Problems**; click an entry to jump to its line.

Optional editor settings:

| Setting | Behavior |
|---|---|
| **Linked Editing** | Auto-renames matching closing tags in HTML, XML, and JSX |
| **Continue Lists and Comments** | Continues Markdown lists and `///`/`/**` comments on **Enter** (**Shift+Enter** inserts a plain line; **Enter** on an empty item exits the list) |
| **Unicode Highlight** | Flags invisible/ambiguous characters with hover fixes; bulk-replace via `Edit: Replace Ambiguous and Invisible Characters` |

## Previews and Tabs

- Single-clicking a file in Explorer, Search, or Source Control opens a **preview tab** (italic title, reused on next click). Edit, double-click, drag, pin, or press **Ctrl+K Enter** to keep it, or disable **Preview Tabs** in settings.
- Tab-bar view modes (**F7** cycles): Markdown (**Text**, **Both**, **Preview**), CSV/TSV (**Text**, **Table**, edits save back to the file), and layouts (**Code**, **Both**, **Design**, synced live with Hierarchy and Inspector; narrow windows provide overlay buttons on the canvas bar).
- The button beside the Search title opens all matches in a single editable buffer; saving writes back to every modified file.

## Databases

Hex reads SQLite files and PostgreSQL servers without a separate program. Other databases aren't supported.

- **Tables:** open a `.db`, `.sqlite`, `.sqlite3` or `.db3` file. Tables and views are on the left, the rows of the selected one on the right. Rows load 500 at a time while you scroll. Click a column name to sort. The view is read-only, and **Refresh** reads the database again.
- **Servers:** `Database: Connect...` lists the SQLite files and PostgreSQL servers of the open folder. Servers are read from `.env`, `appsettings.json`, `application.properties`, `application.yml` and `compose.yaml`. **Add Server...** takes an address such as `postgres://user@host:5432/database`. Hex never connects before you select **Connect**, and doesn't reconnect when it starts.
- **Passwords:** a password from a project file is used only for the server named there. Otherwise type it beside the server. The checkbox below it saves it in Windows Credential Manager, the macOS Keychain or the Secret Service on Linux, for this server, port, user and database only.
- **Encryption:** connections to other computers use TLS, and the certificate must be valid for the host. If it isn't, or if the server doesn't support TLS, Hex asks each time before it connects anyway. Connections to this computer aren't encrypted.
- **Statements:** in a `.sql` file, `Ctrl+Enter` runs the statement at the cursor, or the selected text. `SQL: Run All Statements` runs the file and stops at the first error. The rows of the last query appear below the editor.
- **Completion:** tables and columns of the connected database are offered in `.sql` files. Type `.` after a table or its alias for its columns.
- **Database:** Hex uses the SQLite file in the open folder. If there are several, or a server, select one from the list. Click its name above the rows to select another one.
- **Allow Changes:** off by default for each connection. Off, a SQLite file is opened for reading only, and PostgreSQL runs each statement in a read-only transaction that is rolled back. On, Hex asks before `DELETE` or `UPDATE` without `WHERE` and before `TRUNCATE` and `DROP`, with the number of rows where it is known.
- **Transactions:** after `BEGIN` the connection stays in the transaction until `COMMIT` or `ROLLBACK`. Closing the tab rolls it back.
- **Agents** read a database with `read_file` after you allow it. The rows are sent to the provider of the agent. You can allow SQLite files and servers on this computer for the whole chat. Hex asks for each query if the server is on another computer, if the user may do more than read, or if the query calls a function that Hex doesn't know. Agents reach only servers that you have connected, get at most 100 rows for a query, and can't change a database.

## Split Editor

**Ctrl+\\** toggles a side-by-side split; each pane maintains independent tabs and breadcrumbs. The same file can be open in both panes with live synced edits.

| Action | Input |
|---|---|
| Move tab to other pane | Drag tab, or `Ctrl+K Shift+Right` / `Ctrl+K Shift+Left` |
| Split at an edge | Drag tab to editor edge |
| Focus other pane | `Ctrl+K Ctrl+Right` / `Ctrl+K Ctrl+Left` |
| Open file to the side | `Ctrl+Enter` in Explorer, `Ctrl+P`, or Search |
| Open definition to the side | `Ctrl+K F12` or `Ctrl+Alt+click` |

## Source Control

**Ctrl+Shift+G** opens **Source Control** (branch sync counts, commit box, **Commit**, staged changes, working changes, stashes, and commit log; **Ctrl+F** filters files and commits).

- Hover or select an entry for **+** (stage), **−** (unstage), and discard. **Discarding changes can't be undone** (Hex prompts for confirmation); discarding all changes leaves untracked files intact.
- Clicking **Commit** with nothing staged asks whether to commit all changes; the dropdown arrow next to **Commit** offers amend and other actions.
- The log loads the latest 350 commits (click the last row to load older commits, or search any commit hash). Clicking a commit opens a reusable diff tab.
- **Copy Permalink** in the Git menu (`Git: Copy Permalink to Line`) copies a commit-pinned remote URL for the selected lines.

## Comparing Changes

Clicking a file in Source Control opens a word-level diff. Use **Alt+F5** / **Shift+Alt+F5** to jump between hunks and **Alt+F6** to switch sides.

- Each hunk provides **Stage** and **Revert** (or **Unstage** in staged diffs).
- Tab-bar controls switch **Side by Side**, **Unified**, and **Values** (named field diffs for scenes, prefabs, and layouts); the `...` menu hides unchanged lines and ignores trailing whitespace globally (click collapsed lines to expand).
- Unstaged working-tree diffs are editable on the right (**Ctrl+S** saves). Use `Git: Open File from Diff` to open the full file, or `File: Compare Active File With...` for non-Git diffs.
- **Image diffs:** side-by-side or overlay slider, plus **Difference** (pixel diff highlight and count) with synchronized pan/zoom and live reload. Select two images in Explorer to compare them.

## Resolving Merge Conflicts

Conflicted files appear at the top of Source Control. The 3-way merge editor shows your version (blue) and incoming version (purple) above the editable result. Non-overlapping changes—including separate properties on the same entity—merge automatically with source annotations; conflicting hunks default to your version.

| Shortcut | Action |
|---|---|
| `Alt+1` / `Alt+2` | Take yours / take incoming |
| `Alt+3` / `Alt+4` | Take both (either order) |
| `Alt+F5` / `Shift+Alt+F5` | Next / previous conflict |
| `Escape` | Hide conflict card |

- **Show Base** displays the common ancestor; the `...` menu accepts one side for all remaining conflicts or resets.
- **Complete Merge** (**Ctrl+S**) saves and stages the file (closing earlier preserves partial choices). Finish with **Commit Merge** in Source Control, or **Abort** to restore pre-merge state.

## Running and Debugging

| Shortcut | Action |
|---|---|
| `F5` / `Ctrl+F5` / `Shift+F5` | Start or continue / run without debugging / stop |
| `F9` | Toggle breakpoint |
| `F10` / `F11` / `Shift+F11` | Step over / step into / step out |
| `Ctrl+Shift+Y` | Open Debug Console (evaluate expressions in the paused frame) |
| `Ctrl+Shift+M` | Open Problems (**Errors**, **Warnings**, **Notes** filters; **Set Up** installs missing language tools; known diagnostics offer quick-fix and raw-message buttons) |

- Inline variable values display beside paused lines.
- **Web pages:** F5 on a project such as React or Vue starts its server, then opens the page in Chrome or Edge with a separate profile that Hex creates. Breakpoints hold in the page and in the server. Firefox isn't supported because js-debug can't control it.
- **Plain web pages:** a folder with an `index.html` and no `package.json` runs without Node.js. Hex serves it on this machine only and reloads the page when a file changes.
- **Tauri:** F5 starts the program and the server of its page. Breakpoints in the page work on Windows. macOS and Linux show the page with WebKit, which js-debug can't control.
- **Java:** F5 needs the Java debugger, which is part of the Eclipse JDT Language Server. Hex offers to download both (54 MB). The first start takes longer because the language server reads the Gradle or Maven project.
- **Several programs:** if a folder has a server and a page, F5 starts both. **Shift+F5** stops both.
- **Addresses:** while a server runs, its address is in the status bar. Click it to open the page.
- **Docker and Compose:** in a folder with a `Dockerfile` or a `compose.yaml`, **Run Task** offers build, start, stop and logs. Docker must be installed and running.
- **CMake presets:** if a project has a `CMakePresets.json`, Hex configures, builds and tests with its presets.
- Action prompts (such as Workspace Trust) stay in the lower-right corner until answered or dismissed. **Ctrl+Shift+A** runs the primary action of the latest notification, or focuses prompts that require confirmation. Click the status-bar bell for notification history.

## Terminal

**Ctrl+`** toggles a project-root terminal. **Run Selected Text** in the Terminal menu executes the selection (or current line). The maximize button expands the terminal until you refocus the editor.

PowerShell, Git Bash, and Command Prompt have automatic shell integration (no shell config edits; unavailable for Zsh, Fish, and WSL; toggle via **Shell Integration**): syntax highlighting, completion, per-command status blocks (green success, blue running, red failure) with timestamp, duration, exit code, and test pass count, plus hover actions to copy output, rerun, fold, or **Ask Agent** on failures.

| Command | Action |
|---|---|
| `Terminal: Go to Previous Command` | Scroll to previous command block |
| `Terminal: Copy Output of Last Command` | Copy last command output |
| `Terminal: Go to First Error of Last Command` | Jump to first error file and line |
| `Terminal: Run Last Command on Save` | Rerun last command on file save |

## Testing

**Test Explorer** (**Ctrl+E T**) lists unit and `@scene(...)` tests.

| Shortcut | Action |
|---|---|
| `Ctrl+R A` | Run all tests |
| `Ctrl+R T` | Run test at cursor |

- Failed tests display the failure reason and clickable source location (keyboard: **Right** enters actions, **Escape** returns to list).
- Parameterized test failures report the minimal failing input and reuse it on subsequent runs until fixed.
- `Test: Debug Failed Test` reruns a failed test with the same failing values and pauses at the failure for reverse stepping.

## Agents

**Ctrl+Alt+A** opens the **Agentic** workspace (supports installed Claude Code, Codex, and Antigravity CLIs plus local `llama.cpp` models). Use `@` to reference files, symbols, or entities. Agents can edit files/scenes, run tests, launch headless games, debug, and step backward in time.

- **Model and effort:** **Ctrl+Alt+M** or the button below the message input lists the models of all installed programs. **Left** and **Right** set the effort level. **Use as Default** applies to new chats of that program or in the current project. A model that isn't listed can be entered by name.
- **Permissions:** **Ask First** (confirms edits and commands), **Ask Before Commands** (allows edits, confirms commands), **Plan Only** (read-only), plus **Approval by Model** and **Never Ask**. Prompts appear inline and as corner cards; **Ctrl+Alt+.** jumps to the next chat needing input.
- **Changes** on the right shows line-by-line diffs with per-hunk, per-file, and per-turn revert (preserving your own edits). Subagents appear nested under their parent chat.
- **Privacy and trust:** chat messages and everything an agent reads are sent to that agent's provider; only local models keep data on this machine. External agent CLIs never start in untrusted folders. See `docs/agents.md` in the Hex repository for exact data flow and limits.

## Selecting Several Entities

In scenes, **Ctrl+click** toggles entity selection; drag on empty space (2D) or **Shift+drag** (3D) for marquee selection. In the scene tree, **Shift+click** selects a range and **Ctrl+A** selects siblings. Multi-selection transforms entities together and edits shared Inspector fields (differing values display `-`).

## Building Worlds

The Engine workspace has these tools for 3D scenes. Each change is one undo step, and agents have the same tools.

- **Terrain:** select a `Terrain3D` to show the brush panel. Sculpt raises, lowers, flattens and smooths, and has landforms, ramps, terraces and erosion. Apply to Whole Terrain uses the tool everywhere.
- **Height maps:** in Sculpt, choose **Import Height Map as Layer** for EXR, PNG or RAW. Edit the lowest and highest elevations in meters and choose **Add to Terrain** or **Replace Terrain**. Whole Terrain fills the existing terrain. Use a custom width, depth and position to place the map inside the viewport outline. Export as EXR to preserve elevations in meters, or as 16-bit PNG or RAW.
- **Edit Layers:** In Sculpt, open Edit Layers and choose Base or add a layer. Hex saves height differences in the tiles you touch. Use the eye to include the layer in the scene, the slider to change its strength and the lock to prevent sculpting. The row menu can duplicate or remove a layer. Flatten and Erode use the terrain's height when the edit starts. Roads, rivers and holes are applied over the result.
- **Erosion:** Hydraulic Erosion washes out valleys. With Thermal Erosion, slopes steeper than the talus angle slide down. Apply to Whole Terrain works on the selected layer in the background. You can cancel while it runs or undo the completed operation in one step.
- **Paint, Foliage and Biomes:** Paint covers with terrain layers, Foliage with grass and single plants. Biomes paint ground, grass and plants together. If the project has no models for a biome, the panel offers those of the module Forest Sample with their size and license.
- **Scatter:** select a path, river, lake or object and choose Scatter in the context menu. Without a selection, paint an area. Select the group again to change it. Objects that you moved by hand stay. Update places the others again after the ground has changed.
- **Roads and paths:** select a `Path3D` and open **Road** to choose a material. In **Along Path**, add models for each curb, wall or row of posts and choose **Repeat** or **Bend**. Use **Cable** to add a cable, rope or pipe. Moving a control point updates the attached geometry.
- **Floor plans:** Draw a closed outline and add any inside walls. Select a wall and drag its upper edge to move it. Use **Openings** to place doors and windows and **Roof** to choose the roof. The Inspector lists the rooms and their areas.
- **Edit Shape:** Open the tool on a block or floor plan, then select a face, edge or corner. Drag a handle or type a distance while dragging. The panel also has Extrude, Inset, Bevel, Cut, Delete and face material controls.
- **Replace with Art:** Choose a project model or prefab fitted to the selected blocks. Use **Restore Blocks** to bring back the original shapes.
- **Building Kit:** Open the palette to place project prefabs that have a `KitPiece3D` on their root. Press **R** to turn a piece. Matching connections snap together. Use **Row** or **Area** to place several at once.
- **Copies:** Arrange > Array in the context menu places copies in a line, in a circle or mirrored.

## Clothes module

The optional Clothes module has garments that fit the Woman character. If it is installed, the Outfit page shows them with the badge **Module**. Double-click a garment or drag it onto the figure to wear it. Hex copies its folder into `clothes` in the project, with a `.credits.json` file beside each model, so the project and an exported game don't need the module. Files of the project aren't overwritten: if another file has the same name, the copy gets a folder with a number, such as `clothes/flats_2`. Then choose **Detect Covers**, because other garments name the measured zones by the first folder. Without the module, choose **Install…** in the Outfit page to open the modules of the installer.

The Double Breasted Jacket includes a shirt and tie. Don't wear the Fisherman Sweater below it: the sweater shows through the jacket.

## Garment layers

The Outfit page lists the outermost garment first. In the garment inspector, choose **Layer** to set its order from 0 to 9. **Default** follows the slot. For example, set a tucked top to layer 3 so it sits below trousers at layer 4. The Outfit page warns when two garments on the same layer cover a common measured skin zone. Choose **Detect Covers** after changing the layers.

## Saved outfits

An `.outfit.hor` file stores the worn garments with their tint, denier and wear. In the Character Editor, choose **Outfit > Save as Outfit…** to save the current combination. Choose a saved outfit in the list to wear it again.

## Editing Hair

Select a figure and choose **Edit Character > Hair**. The page opens the groom named by that figure. A model opened directly uses the groom beside it.

- Press **1** through **8** for **Comb**, **Cut**, **Grow**, **Thicken**, **Thin Out**, **Clump**, **Wave** and **Frizz**. Drag across the hair to make a stroke. Hold **Shift** to smooth, or **Ctrl** to reverse Grow, density and map brushes.
- Turn off **Keep length** to stretch a guide while combing or smoothing. Use **H** to drag guide handles while keeping the segment lengths.
- Use **P** to draw a Parting Line. Drag any of its five points to adjust the part. Use **T** to place a Hair Tie and drag its center left to tighten it.
- Drop a PNG or JPEG onto the viewport to show it beside the head. Use **Remove** to clear the reference.
- Adjust Radius with **[** and **]**, or use the Radius, Strength and Falloff controls. **Mirror** shows the brush on both sides of the head and applies it to both.
- Select a region in the right panel to adjust its length and density. **Alt+click** a strand to select its region, or **Alt+drag** vertically to change the region's length.
- Select **Handles** or press **H** to choose a guide. Drag one of its points to move it while the guide keeps its segment lengths.
- Use **Undo** to take back a stroke, or choose a step in **History** to jump there. Select **Compare** or hold **C** to see the saved groom. **Save** writes the changes to its file.

## Material Editor

Double-click a `*.material.hor` file in Assets or its reference in the Inspector. In the Character Editor, use **Outfit > Fabric > Edit Material** to edit the selected garment's material.

- **Variants** lists related materials. **Create Variant** makes a new material that inherits the selected material.
- **Wear** controls the wear amount and the order, placement, and settings of effects such as scratches or dust. **Add Wear** adds an effect to the material.
- **Used By** lists garments and scenes that use the selected material. Double-click a row in the standalone Material Editor to open its source.
- If a material fails to load, select **Open as Text** to edit its source.

## Saving and Recovery

- Hex snapshots unsaved edits (including scenes and prefabs) ~1 second after typing and restores them after a crash or power loss (a single undo reverts to disk).
- **Auto Save** saves after typing pauses; **Auto Save on Focus Change** saves on tab/window switch. With either enabled, closing a tab saves silently. **Externally modified files are never overwritten automatically.**
- External disk edits reload automatically; non-overlapping unsaved edits merge cleanly (remaining unsaved), while same-line conflicts prompt before overwriting. Deleted open files remain open and recreate on **Ctrl+S**.
- Legacy encodings (such as Windows-1252) are preserved on save and shown in the status bar (click for `Reopen with Encoding...` or `Save with Encoding...`).

## Settings and Shortcuts

- **Ctrl+,** opens Settings (instant save; search matches VS Code/Visual Studio names; dots mark overrides; arrows reset). **User** settings are global; **Project** settings save in `.hex/` for version control. **Open Settings File** edits raw settings text.
- **Ctrl+K Ctrl+S** opens Keyboard Shortcuts (search by name or keystroke; **Enter** binds, **Delete** clears, **Backspace** resets). Bindings are context-scoped; same-context conflicts prompt before reassigning. Enable **Visual Studio Keymap** in settings to adopt Visual Studio defaults while keeping custom bindings.

## Next Steps

- **Help > Your First 3D Game**: walkthrough from empty project to published 3D game.
- **Help > Writing an Extension**: adding custom commands to Hex (create via **New Project** → HIDL, press **F5** to load live).
