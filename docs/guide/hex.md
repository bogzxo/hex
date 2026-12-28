# Getting Started with Hex

**Ctrl+Shift+P** opens the command palette with every command of Hex. It also searches files, symbols, settings and text, and shows the shortcut of each command. To change settings and shortcuts, use `Preferences: Open Settings` (**Ctrl+,**).

On a Mac, use Cmd instead of Ctrl.

## Start Screen

When no file is open, the start screen lists recent projects. The large card is the last project, with its scene or the last edited lines. Press **Enter** or click a card to open it, and use the arrow keys to select another one. **Remove from Recent** in the context menu, or **Delete**, removes a card along with the thumbnail and summary that Hex stores for it. The project itself isn't changed.

Without recent projects, the cards are suggestions. The first one opens a small game and shows how changing one number changes the jump height.

The left side has commands to create, open and clone projects, and the first steps. To hide the first steps, right-click them.

## Workspaces

Switch between workspaces at the top of the window.

| Workspace | Purpose |
|---|---|
| **Code** | Edit code and layouts |
| **Engine** | Edit scenes and prefabs, play the game |
| **Agentic** | Work with agents |
| **Terminal** | Full-window terminals |

All workspaces share the same project. When you save a script in Code, the game running in Engine reloads it. If the script has errors, the game continues with the previous version, and the errors are listed in Problems. Code shows scenes as text. **Preview** at the right end of the tab bar shows the scene next to its text, in 2D or 3D. It is off by default, and Hex remembers it for each project.

## Navigation

| Shortcut | Action |
|---|---|
| Ctrl+Shift+P | Search commands, symbols, files, settings and text |
| Ctrl+P | The same, with files first |
| Ctrl+T | Search files and symbols |
| Ctrl+G | Go to line |
| Ctrl+Shift+. | Go to symbol in this file |
| F12 | Go to definition. On the definition itself, list the references |
| Ctrl+click | Go to definition. Also opens URLs in the browser and follows Markdown links |
| Shift+F12 | Find all references |
| F7, Shift+F7 | Next and previous reference in this file. In HIDL scripts, F7 toggles the execution heatmap, in Markdown the preview, in CSV files the table. In layouts, it switches between code, both and design |
| Alt+Left, Alt+Right | Go back and forward |
| Ctrl+K Ctrl+Q | Go to the last edit. Repeat for earlier ones |
| Ctrl+Alt+Left, Ctrl+Alt+Right | Move by word part, for example in `oneTwo` or `one_two` |
| Ctrl+Tab | Switch to the last used tab |
| Ctrl+Shift+E | Show the Explorer |
| F6 | Focus the next part of the window: editor, panel, side bar |
| Ctrl+1 | Focus the editor |

A prefix limits the palette: `>` for commands, `@` for symbols in this file, `#` for symbols in the project, `:` for a line, and `?` for help on prefixes. `= 6 * 7` calculates an expression, and Enter copies the result. **Ctrl+Enter** opens a file to the side. **Ctrl+Up** and **Ctrl+Down** move between result groups.

`File: Open Recent...` lists recent folders and files. **Ctrl+K F** closes the folder and its files. Files with unsaved changes stay open.

`Git: Clone Repository...` clones a Git repository. Enter a URL, or `owner/name` for GitHub, then select the parent folder. Cloning runs in the background, with its progress in the status bar. A notification offers to open the result.

## Windows

**Ctrl+Shift+N** opens an empty window, `File: Open Folder in New Window...` one with a folder. On startup, Hex restores the first window. If you close the first window before another one, Hex restores the other one instead.

**Ctrl+F11** moves the Engine workspace to its own window, for example on a second display. You can also use the button next to **Engine**, or drag **Engine** out of the window. Right-click it to select a display. Both windows belong to the same instance: saved scripts are reloaded in the game, and clicking a script or an error opens it in the code window. At a breakpoint, the code window shows the line while the game stays visible.

To dock the workspace again, press Ctrl+F11, click **Dock in Hex** or close its window. Unsaved changes are kept. The project remembers the position of the window.

**F11** toggles full screen. While debugging, F11 is Step Into, so use **Shift+Alt+Enter** instead.

## Find and Replace

| Shortcut | Action |
|---|---|
| Ctrl+F, Ctrl+H | Find and replace in this file |
| Ctrl+Shift+F, Ctrl+Shift+H | Find and replace in the project |
| Alt+O | Search only in open files |
| Up, Down | Previous and next search term, in the search field |
| F3 | Next match in this file |
| F4, Shift+F4 | Next and previous result in all files |
| Alt+Enter | Select all matches, each with its own cursor |

The button with the three dots shows the fields for files to include and exclude.

With regular expressions enabled, `\n` matches the end of a line, in the search as well as in the replacement. Pasting several lines into the search field converts them to such an expression. In a replacement, `$1` is the first capture group. `\u$1` capitalizes its first letter, `\U$1` converts it to uppercase, and `\l` and `\L` do the same for lowercase.

Files over 4 MB are skipped. Their number is shown below the results. To include them, click **Search These Files**.

## Editing

| Shortcut | Action |
|---|---|
| Ctrl+Space | Show suggestions |
| Ctrl+. | Show quick fixes |
| F2 | Rename symbol |
| Shift+Alt+F | Format document |
| Shift+Alt+O | Organize imports and remove unused ones |
| Alt+Up, Alt+Down | Move line up or down |
| Ctrl+Alt+Up, Ctrl+Alt+Down | Add cursor above or below |
| Shift+Alt+drag | Column selection |
| Ctrl+Shift+Alt+arrow keys | Column selection with the keyboard |
| Ctrl+Shift+[, Ctrl+Shift+] | Fold and unfold |
| Ctrl+K Ctrl+0, Ctrl+K Ctrl+J | Fold and unfold all |
| Ctrl+K Ctrl+-, Ctrl+K Ctrl+= | Fold and unfold all except the current region |
| Ctrl+K Ctrl+8, Ctrl+K Ctrl+9 | Fold and unfold all `#region` blocks |
| Ctrl+K Ctrl+, | Fold selected lines |
| Ctrl+\ | Split editor |
| Ctrl+K Ctrl+\ | Split editor down |

`Snippets: Surround with Snippet...` wraps the selected lines, for example in an `if` or a loop. Snippets use the format of VS Code. `Snippets: Configure Snippets for This Language` opens the file for your own snippets. Snippets that contain `$TM_SELECTED_TEXT` can also wrap a selection. With multiple cursors, snippets and suggestions are inserted at each cursor.

`Edit: Toggle Column Selection Mode` selects columns with every drag. While it is on, the status bar shows it. Click it there to turn it off.

These features can be turned off in the settings:

| Setting | Effect |
|---|---|
| **Linked Editing** | In HTML, XML and JSX, renames the matching tag while you type |
| **Continue Lists and Comments** | Enter continues Markdown lists and documentation comments such as `///` or `/**`. Enter in an empty list item ends the list, **Shift+Enter** starts a plain line |
| **Unicode Highlight** | Highlights invisible and ambiguous characters, for example in code copied from a website or chat. Hover over one for details and a fix |

`Edit: Replace Ambiguous and Invisible Characters` replaces all of these characters in the selection or, without a selection, in the file.

In Markdown, pasting a URL over selected text creates a link.

Renaming a symbol also changes files that aren't open. They are opened in tabs with unsaved changes. The notification shows how many, and **Undo** reverts the whole rename. The same applies when you rename or move a file in the Explorer that other files import.

Errors are underlined. **Ctrl+Shift+M** lists them in Problems. Click one to go to its line.

## Previews and Tabs

A single click in the Explorer, the search results or Source Control opens a file in a preview tab, with its title in italics. The next file reuses this tab. To keep it open, edit the file, double-click or drag the tab, pin it, or press **Ctrl+K Enter**. To always open files in their own tabs, turn off **Preview Tabs** in the settings.

Markdown files have **Text**, **Both** and **Preview** at the right end of the tab bar, CSV and TSV files **Text** and **Table**, layouts **Code**, **Both** and **Design**. **F7** switches between them. Changes made in the table are saved to the same file.

The design view of a layout shows its elements in the Hierarchy on the left and their properties in the Inspector on the right. Changes there and on the canvas are written to the code, and changes to the code appear on the canvas immediately. In narrow windows, the two buttons at the ends of the canvas bar open the Hierarchy and the Inspector over the canvas.

The button next to the search title opens all results in one editor. Click a file name above an excerpt to open that file. Saving writes your changes to all files.

## Split Editor

**Ctrl+\\** splits the editor. Press it again to close the split. Each side has its own tabs and a path above the text.

| Action | Shortcut or mouse |
|---|---|
| Move a tab to the other side | Drag it there, or Ctrl+K Shift+Right and Ctrl+K Shift+Left |
| Split at an edge | Drag a tab to that edge of the editor |
| Focus the other side | Ctrl+K Ctrl+Right and Ctrl+K Ctrl+Left |
| Open a file to the side | Ctrl+Enter in the Explorer, in Go to File (Ctrl+P) or on a search result |
| Open a definition to the side | Ctrl+K F12, or Ctrl+Alt+click |

A file can be open on both sides. Edits appear on both, and closing one tab doesn't affect the other.

## Source Control

**Ctrl+Shift+G** opens Source Control. From top to bottom, it shows the branch with its incoming and outgoing commits, the commit message, **Commit**, staged changes, changes, stashes and commits. Collapsed sections show the number of their entries.

Hover over or select an entry to show its buttons. **+** stages a file, **−** unstages it, and the arrow discards its changes. Discarding can't be undone, so Hex asks for confirmation. Discarding all changes doesn't affect new files. If nothing is staged, **Commit** asks whether to commit all changes. The arrow next to the button has more options, for example amending the last commit. **Ctrl+F** filters files and commits.

Source Control lists the latest 350 commits. The filter searches these, and the last row loads older ones. A hash finds any commit. Click a commit to show its changes in a tab, which the next commit reuses unless you pin it.

**Copy Permalink to Line** in the Git menu copies a link to the selected lines on GitHub or another host. The link refers to the current commit, so it stays valid when the file changes.

## Comparing Changes

Click a file in Source Control to compare it with the version in Git. Changed words are highlighted within their lines. The header of each side shows its version, for example the last commit or the working file.

| Shortcut | Action |
|---|---|
| Alt+F5, Shift+Alt+F5 | Next and previous change |
| Alt+F6 | Focus the other side |

The current change has the buttons **Stage** and **Revert**, or **Unstage** in a staged file. They are also in the context menu.

The right end of the tab bar has the change number, the arrows, and **Side by Side** or **Unified**. For scenes, prefabs and layouts, **Values** lists changed values by name. The menu with the three dots hides unchanged lines and ignores trailing whitespace. These options apply to all comparisons. Click a row of hidden lines to expand it.

If a file isn't staged, you can edit the right side and save it with **Ctrl+S**. `Git: Open File from Diff` opens the file itself. `File: Compare Active File With...` compares two files without Git.

Images are compared side by side, or on top of each other with a draggable divider. **Difference** highlights changed pixels and shows their number. Zoom and position are synchronized. If another program saves the image, the comparison updates. You can also select two images in the Explorer to compare them.

## Resolving Merge Conflicts

If a merge has conflicts, Source Control lists the affected files at the top. Click one to open the merge editor. Your version (blue) and the incoming version (purple) are at the top, the result is at the bottom. You can edit the result directly.

Changes made on only one side are merged automatically, including individual values. For example, if one side changed the width of a door and the other its color, the result has both. A note after such a line shows where the values come from.

Changes made on both sides are conflicts. The result contains your version until you resolve them.

| Shortcut | Action |
|---|---|
| Alt+1 | Take your version |
| Alt+2 | Take the incoming version |
| Alt+3, Alt+4 | Take both, in either order |
| Escape | Hide the conflict card |
| Alt+F5, Shift+Alt+F5 | Next and previous conflict |

**Show Base** shows the common ancestor. The menu with the three dots takes one side for all remaining conflicts, or resets the result.

**Complete Merge** or **Ctrl+S** saves and stages the result. If you close the tab before that, Hex keeps your decisions until you open the file again. When all conflicts are resolved, **Commit Merge** in Source Control completes the merge. **Abort** restores the state before the merge.

## Running and Debugging

| Shortcut | Action |
|---|---|
| F5 | Start debugging, or continue |
| Ctrl+F5 | Run without debugging |
| Shift+F5 | Stop |
| F9 | Toggle breakpoint, same as clicking next to the line number |
| F10 | Step over |
| F11 | Step into |

While the program is paused, variable values are shown next to the code. **Ctrl+Shift+Y** opens the Debug Console, which evaluates expressions in the current stack frame.

**Ctrl+Shift+M** opens Problems, which lists errors from language servers and the last build by file. Click an entry or press **Enter** to go to its line. If the open file hasn't been checked, Problems shows the reason, and **Set Up** installs what is missing. **Errors**, **Warnings** and **Notes** above the list are filters. Known errors have a short explanation and two buttons, one for the fix and one for the original compiler message.

Prompts, for example whether to trust a folder, appear in the lower right corner and stay until you answer or close them. **Ctrl+Shift+A** selects the first action of the latest one. If the action requires care, the shortcut only focuses the prompt. The bell in the status bar opens the notification history.

## Terminal

**Ctrl+`** opens a terminal in the project folder. **Run Selected Text** in the Terminal menu runs the selected lines, or the current line without a selection. The context menu has commands to copy, paste, search and split. The button with the four corners at the right end of the panel maximizes it. It is restored when you focus the editor or open a file.

PowerShell, Git Bash and Command Prompt have shell integration: Hex detects each command, its exit code and its folder. This enables syntax highlighting and completion of the command line. Each command is a block with a colored bar: green for success, blue while running, red for failure. The right side shows start time, duration and exit code, and for tests how many passed. Hover over a block to copy its output, run it again or fold it. If agents are enabled, **Ask Agent** sends them a failed command.

| Command | Action |
|---|---|
| **Terminal: Go to Previous Command** | Scrolls to the previous command |
| **Terminal: Copy Output of Last Command** | Copies its output |
| **Terminal: Go to First Error of Last Command** | Opens the file and line of the first error |
| **Terminal: Run Last Command on Save** | Runs the last command each time you save |

Shell integration doesn't modify your shell configuration. It isn't available for Zsh, Fish and WSL. To turn it off, use **Shell Integration** in the settings.

## Testing

**Test Explorer** (Ctrl+E T) lists all tests, for example `test "the gate opens" { … }`. Tests with `@scene(scenes.Level)` run in that scene without a window, and the list shows the scene next to their name.

| Shortcut | Action |
|---|---|
| Ctrl+R A | Run all tests |
| Ctrl+R T | Run the test at the cursor |

Failed tests show the reason below their name. Click the location to open the line. With the keyboard, Right moves to the location and its buttons, and Escape returns to the list.

Tests with parameters run with many values. A failure is reported with the simplest values that cause it, and the next run uses the same values until the test passes.

`Test: Debug Failed Test` runs a failed test again with the same values and pauses at the failure. From there you can step back.

## Agents

**Ctrl+Alt+A** opens the Agentic workspace. Available agents are Claude Code, Codex and Antigravity, if they are installed and signed in, and local models. Describe the task, and use `@` to reference files, functions or entities. Agents use the tools of Hex: they can edit code and scenes, run tests, play your game, pause it at a line and step back in time.

Select the permissions of an agent below the message. **Ask First** asks before every change and command. **Ask Before Commands** allows it to edit files, but asks before it runs commands. **Plan Only** doesn't allow any changes. Questions appear at the end of the chat and in the lower right corner.

**Changes** on the right shows the edits line by line. You can revert a single change, a file or a whole turn. Your own edits are kept. Agents can start other agents for parts of a task, which are listed below their chat. **Ctrl+Alt+.** goes to the next chat that requires your input.

Your messages and everything an agent reads are sent to the provider of the agent. Only local models keep this data on your machine. In untrusted folders, the programs of these agents aren't started. For exactly what is sent, see `docs/agents.md` in the repository of Hex.

## Selecting Several Entities

Ctrl+click adds an entity to the selection or removes it. In a 2D scene, drag from an empty spot to select everything the rectangle touches. In 3D, hold Shift while dragging. In the scene tree, Shift+click selects a range, and Ctrl+A selects all entities on the same level.

Selected entities are moved, rotated and deleted together. The Inspector edits all of them at once and shows a dash for fields with different values.

## Saving and Recovery

Hex backs up unsaved changes about one second after you type, including scenes and prefabs. After a crash or power failure, they are restored on the next start. A single undo returns to the version on disk.

**Auto Save** saves files shortly after you stop typing. **Auto Save on Focus Change** saves when you switch to another tab, another part of the window or another program. With either one, closing a file saves it without asking. Files that were changed by another program are never overwritten automatically.

If another program changes an open file, Hex loads the new version. If you have unsaved changes in other lines, Hex merges both, and the result stays unsaved. For changes in the same lines, Hex asks and doesn't overwrite anything automatically. If a file is deleted, its tab stays open and is marked, and **Ctrl+S** creates the file again.

Files in older encodings, for example Windows-1252, are saved in their original encoding, which is shown in the status bar. If it was detected incorrectly, click it and use `Reopen with Encoding...`. To convert the file, use `Save with Encoding...`.

## Settings and Shortcuts

**Ctrl+,** opens the settings. Changes apply immediately and are saved automatically. The search also finds settings by their names in other editors. A dot before a name marks a changed setting, and the arrow after the name resets it.

**User** settings apply to all projects. **Project** settings override them for the open project and are stored in its `.hex` folder, so you can share them with your team. **Open Settings File** opens the settings as text.

**Ctrl+K Ctrl+S** opens the keyboard shortcuts. Search by name, or press a shortcut to find its command. Enter assigns a new shortcut, Delete removes it, and Backspace resets it. A shortcut can have different commands in different contexts, for example in the editor and in the Engine workspace. Conflicts within the same context are marked, and Hex asks before it reassigns a shortcut.

To use the shortcuts of Visual Studio, turn on **Visual Studio Keymap** in the settings. Your own shortcuts are kept.

## Next Steps

- **Your First 3D Game** in the Help menu covers everything from an empty folder to a published game.
- **Writing an Extension** in the Help menu shows how to add your own commands to Hex.
- **New Project** creates a working project. For extensions, select HIDL. F5 then starts the extension in this instance of Hex.
