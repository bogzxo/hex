# Changes before 5.0

## Changes from release 17 to 5.0

### Breaking changes

- **Data folder.** Settings, shortcuts, open files, unsaved text, notes, extensions and installed tools are copied from `%LOCALAPPDATA%\HexRust` to `%LOCALAPPDATA%\HexRS` at first start. The old folder isn't changed.
- **HIDL tests have a new syntax.** `test "the gate opens" { … }` with `assert` replaces functions named `test_…`, which are ordinary functions now.
- **HIDL ranges belong to the type.** `speed: f32 in 10 to 600 = 180` replaces `@range`. A bound can be another field.
- **Hex no longer installs modules.** `hidl` and the player come with the installer. The commands Modules: Install and Modules: Uninstall are removed.
- **Settings apply immediately.** Save and Cancel are removed. Every reset can be undone.
- **Settings without an effect are removed**, among them HDR, Persistent Process and Start at Login. An old settings file still loads.
- **Devices is removed** until pairing and encryption are implemented.

### Moved and renamed

- **File** contains Settings, Keyboard Shortcuts and Extensions. Paths, Compare with Saved and Time Machine are in File > Current File, commands that close tabs in File > Close.
- **Selection** is part of Edit, in Select, Lines and Cursors. Rename Symbol is in Edit too.
- **Go** contains Call and Type Hierarchy, changes and bookmarks. **Run** contains build commands and tasks. Word wrap and the minimap are in View > Editor.
- **Only in the palette:** Refresh Explorer, Refresh Source Control, Open Sample Project, Toggle Compact Title Bar, Copy Call Stack, Pull (Rebase), Open in Engine, Your First 3D Game and Writing an Extension.
- **Publish** in the Run menu replaces HIDL Build Center and Build Standalone Executable.
- **Toggle Diff View Mode** is called Unified View and is in the menu of a comparison.
- **Activity bar:** Agents is in the title bar and Extensions in the File menu. Outline is below the file tree. Show All Tools is removed, because every view is visible from the first start.
- **Debug toolbar and state** are at the right end of the tabs and in the status bar, not above the code.
- **Preview, Text and Table** are switches at the right end of the tabs. F7 toggles them.
- **Multibuffer** is called Excerpts, and Accept All in a merge is called Accept … for Remaining Conflicts.
- **Engine viewport:** Realtime is in the Lit menu, Arrange appears while several entities are selected.

### Changed behavior

- **Discard All Changes** keeps untracked files.
- **An undecided merge conflict** shows your version in the result, not the common ancestor. Escape no longer closes the merge editor.
- **Explorer** hides `.hex`. Show Hidden Files shows it.
- **Sorting a CSV column** changes only the view. Save Sort Order to File changes the file.
- **The minimap of the terminal** is off by default, and Line Spacing is a setting.

### Interface

- **One palette.** Ctrl+Shift+P searches commands, symbols, files and settings, and shows how many text matches there are. Ctrl+P opens the same list with files first. `>`, `@`, `#`, `:` and `?` still narrow it.
- **Menus are regrouped** and show why an entry is disabled. They can be used with the keyboard alone: Alt opens the menu bar, Alt and a letter opens a menu.
- **Dialogs are part of the window** and follow the theme. If an action can't be undone or runs untrusted code, no button is highlighted and Enter selects the safe answer.
- **Workspace Trust** shows the full path of the folder. Games that use the network ask before they start in an untrusted folder.
- **Settings** have a page per project, presets, units on every number and a search that includes shortcuts and extensions. Settings and shortcuts can be exported to one file, without keys and sign-ins.
- **Keyboard shortcuts** can be found by pressing them. Conflicts are reported before a shortcut is assigned.
- **The start screen** shows the last projects with a preview, the open files and the number of Git changes.
- **The Engine workspace can be moved to its own window** for a second display.
- **Performance Overview** shows frame times of the last 70 frames and memory per process.

### Editor

- **Find and Replace** share one card. Replace in Files reports the number of matches and files first. For files that aren't open, Time Machine keeps the previous version, and a file whose version can't be kept isn't changed.
- **Save All, Save As and saving while closing** format and fix a file as Ctrl+S does.
- **EditorConfig** also decides on trailing whitespace and the final line break.
- **Peek, hover and problem cards** show the source beside the text. A problem card has a button when there is a single safe fix. F8 opens the card of the next problem.
- **Completions** show details beside the list and the keys below it.
- **Outline and Time Machine** are below the file tree. Time Machine compares and restores earlier saves.
- **CSV files** can be edited as a table with ranges, undo and copy and paste from spreadsheets. Unchanged lines keep their formatting.
- **Search and Quick Open** include files with any extension and report skipped files.
- **Problems** distinguishes "no problems" from "not checked" and states the reason.
- **Languages and Tools** lists the server, debugger, formatter and version for each language, and installs what is missing.
- **New Project** starts with the language and previews the files that will be created. An extension for Hex is a project type too.
- **Python** uses the `.venv` of the project once the folder is trusted.
- **Save** works for a text without a file when its tab or Hex is closed. Hex asks for the file, saves it and closes the tab. Cancel keeps it open.

### Git

- **Source Control is one list** with branch, message, staged and unstaged changes, stashes and the commit graph. It can be used with the keyboard.
- **Merges** open in one tab with both sides above the result. Changes to different values on the same line are merged automatically, and each conflict has its own card.
- **Diffs** fold unchanged lines and have Stage and Revert at each change.
- **Commit search** covers the whole history, also by hash.

### Debugging, tests and output

- **The debug panel** shows why the program stopped and what changed since the last stop, followed by variables, watches, call stack and breakpoints.
- **Time Travel** has a timeline below the code with pinned values as graphs.
- **Tests are listed by result.** Failed tests come first, with message, line, Debug and Rerun. Vitest, Jest, Mocha, Node, Go, Java, C++ and D are supported in addition.
- **Output and Debug Console** support selection, links and incomplete lines.

### Terminal

- **Each command is a block** with status, start time, duration and exit code. Its output can be copied, folded or run again.
- **Tabs show the state** of their shell, such as "running for 14 min" or "exit code 101".
- **Colors with low contrast are adjusted** in every theme.
- **Run Last Command on Save** and **Go to First Error of Last Command** are commands.

### Engine and games

- **New player character** in new 3D games. Existing projects keep their model.
- **Import Clip** also imports animations of the face, hair and cloth for bones with the same name.
- **License texts** beside a model are copied to the `licenses` folder of a published game.
- **Hair materials** no longer let light through and keep their color in the sun.
- **Scene previews** are available beside the text. 3D previews can be orbited and zoomed.
- **Values have units and sliders.** Input accepts other units, such as `40 cm`.
- **Asset thumbnails** are generated in the background and cached outside the project.
- **Publish** shows package size, errors and warnings before the build and runs in the background.
- **Hot reload** also handles added, renamed and deleted scripts.
- **Loading screen** with progress for games and viewports.

### Agents

- Hex starts the coding agents you have installed and signed in to.
- **Turn Off All AI Features** removes agents, predictions and their commands.
- **Agent skills** for HIDL and for Horizon are included.

### Performance and stability

- Large folders, missing language servers, starting shells and stopping a debugger no longer block the window.
- Hex starts without the last folder and files if the previous start failed, and offers to reopen them. Unsaved text is restored.
- Files and folders with non-Latin names no longer crash Hex, and the caret position is correct after non-ASCII text.
- The profile folder is private to its user.

## Release 17

### New

- **The Engine workspace in a window of its own:** Ctrl+F11, the button beside Engine at the top, or dragging Engine out of the window puts the Scene Tree, the viewport, the Inspector and the rest on another display, while you write code in the first window. Both show the same project. A saved script reaches the running game as before, a click on a script or an error opens it in the code window, and at a breakpoint the code window shows the line while the game stays in view. Dock, Ctrl+F11 or closing the window puts everything back, and the project remembers where the window was. The command **Engine: Pop Out Game Window**, which only started the game, is gone.
- **View mode Culling** shows in the viewport what the renderer leaves out and why, in a color and a line pattern for each reason: outside the view frustum, occluded, backfacing, or smaller than a pixel. A legend says what they mean and how many clusters each reason took. The same menu turns frustum culling and occlusion culling off and on.
- **Stats** also says how many objects and clusters were tested, culled and drawn, for the camera and for shadows, and what culling takes of the GPU.
- **Whole places with one stroke:** the brush for a terrain has Meadow, Fir wood and Shore. A click adds the plants and the ground that the terrain lacks, taken from the models and pictures of the project, and a stroke paints all of it together. In a project without models it paints grass and the ground, and says how to give it plants. Paths, bridges and water stay free, and a shore goes down into the water, with patches of reeds along it. A wood has gaps with grass and young trees, ferns stand close to the trunks, and stones lie at the foot of slopes. Ctrl clears a place, and a stroke is one step of undo.
- **The brush for a terrain has three modes at its top:** sculpting the land, painting its ground, and what grows on it. Each place to paint is a tile with a picture of it. The single plants of a terrain are in a list of their own that is closed at first, for whoever wants more ferns in one corner.
- **A stroke is seen while it is painted.** The brush gives its plants straight to the viewport, and only what lies under it grows anew. The scene gets the text once, at the end of the stroke. On a land of 256 by 256 m with a hundred kinds of plants Hex used to stop for a second at a time.
- **A field of plants that is added to a terrain is as large as the terrain** and grows on its base alone, so paths stay free.
- **A new terrain begins with four real grounds:** grass, an earth path to paint, rock that comes by itself where it is steeper than 36 degrees, and the floor of a forest. Hex copies their textures into `textures/grounds` of the project, 19 MB, and nothing is downloaded. Until they come with Hex they are read from the folder in `HEX_GROUNDS`. If they aren't there, the terrain has plain colors as before and the Console says why.

### Better

- **Freeze culling works.** What is rendered stays that of the camera at that moment, whose view frustum is drawn as an outline, so you can fly away and look at it from outside. Until now the entry did nothing.
- **The view modes LOD, Overdraw, Normals, Roughness and metallic, and Lighting only** show what they say, with a legend where colors mean something. Until now they all drew the same as Clusters.
- **The Inspector says what holds where a number isn't set,** such as "From quality" for the triangle budget of an environment and "Sun of the scene" for its time of day. It used to say `null`. A click enters a number, and an emptied box takes it away again.
- A brook, a river or a path that is added while a block or a ramp is in the middle of the viewport lies on the terrain with all its points. It used to float at the height of the block.
- The line that says which language tools are missing waits until the hover card is gone. It used to move the card away from under the pointer, so that a click on its button missed.
- A program that was installed into a folder with an accent or an umlaut in its name is found without restarting Hex.
- **Add Watch and Patch the Fault** open the Debug Console with the beginning of the command typed. They used to say in the status bar how it is done.
- **Ctrl+Shift+B builds from the terminal too.** Three commands that the terminal offered and that did nothing are gone.
- **Ctrl+R in the terminal is the shell's own search through its history.** Hex used to take the key for a list that was always empty. The command Terminal: Run Recent Command lists what was run in the terminals that are open and puts the line you pick on the prompt. The settings Command history and History size, which did nothing in Hex, are gone.

## Release 16, 27 December 2026

### What to know first

- **The fields of `Environment3D` stand in groups,** such as `fog: { density: 0.02 }`, in scenes, in prefabs and in the Inspector, and the component `Weather` has become part of it. A project that still has the old fields has errors until they are changed, and the Problems panel names the places. [The change log of HIDL](https://github.com/bogzxo/hidl/blob/master/CHANGELOG.md) has a table with the old and the new names.
- Hex 16 needs the `hidl` of release 16, which comes with it. Whoever has set a path to another `hidl` in the settings takes the new one there.

### New

- **The Environment tab** stands beside the Inspector and has everything that makes the look of a 3D scene in one place: time of day, weather, sun, sky, fog, wind, light, exposure, bloom, colors and the lens of the camera. Three large controls set the time, the weather from clear to storm, and the look with one pull each. It works on a running game too, and a right click on a value copies its line for a script.
- **Presets of the environment:** eight are there from the start, from a clear morning to a storm. The viewport shows one while the pointer rests on it, a click gives it to the scene, and Save preset makes a file of what the scene has. A script goes over to one with `environment.blend_to(environments.storm, 20s)`.
- **Fog and colors of one place:** a cellar, a cave or a hollow has fog, exposure, bloom and color grading of its own. Four volumes to begin with are in the menu for new entities, and the viewport shows them when its camera is inside.
- **Time of day:** a scene can have a time, with a sun, a moon and stars that follow it. Pull at the time in the Environment tab, or let a day pass by itself with `day_length`.
- **Terrain sculpting:** the menu for new entities has a yard, a valley and a region, flat at first. The brush raises, lowers, smooths, flattens and roughens them, with a ring that lies on the slope. Ctrl does the opposite, Shift smooths, and a stroke is one step of undo. The terrain is saved with the scene, and after a crash Hex brings back what wasn't saved.
- **The Debug Console is a tab of the panel** beside Terminal, Problems and Output. Ctrl+Shift+Y opens it with the cursor in its line, so an expression can be typed at once. Until now the keyboard stayed in the code, and what was typed went into the file.
- **Animations in Assets:** a file that has only animations gets a card of its own, which says how long the animation is or how many there are, and a filter Animations beside Models. It used to say "Can't be shown". Dragged into the viewport or double-clicked, it plays on the character that is chosen. A file that really can't be read says why in its tooltip.
- **Each half of a split editor has its own tabs and its own breadcrumbs**, so it's always clear which file is where. A tab can be dragged into the other half, or to an edge of the text to split the editor there. Ctrl+K Shift+Right and Ctrl+K Shift+Left do the same with the keyboard. A file can be open in both halves, and closing it in one leaves it open in the other. Both rows are there again after a restart.
- **Open to the Side:** Ctrl+Enter opens a file beside the one in use, in the file tree, in Go to File and on a search result. Ctrl+K F12, or a click with Ctrl and Alt, does it with the definition of a name.
- **The terminal knows your commands.** PowerShell, Git Bash and the Command Prompt tell Hex where a command begins, how it ended and in which folder it ran. The line that you type is colored and completed, and the palette can go to the previous command, copy the output of the last one or run it again. The files of your shell stay as they are, and the setting Shell integration switches it off.
- **View: Toggle Maximized Panel** gives the terminal or the problems the place of the editor too, as does the button beside the one that hides the panel. The text comes back when you go to it or open a file.
- **Edit: Fold All Except Here** with Ctrl+K Ctrl+-, **Edit: Unfold All Except Here** with Ctrl+K Ctrl+= and **Go: Parent Fold**.
- **F4 and Shift+F4** go to the next and the previous result of the search in all files, wherever the keyboard is.
- **Notifications: Accept Primary Action** (Ctrl+Shift+A) presses the first button of the newest notification, and **Notifications: Close All** closes them.

### Better

- The code knows a script that the Engine workspace has written, such as that of a new kind of marker, also when the project was opened there.
- An open list closes when something else is pressed.
- A marker that is put down right after its kind was made has its volume and its behaviour. A quick pull turns a marker too.
- A long name on a card in Assets is cut in the middle and keeps its ending. The tooltip has all of it.
- The icons of scripts, layouts, audio and animations on the cards in Assets are about as large as the thumbnails beside them.
- **A notification that asks something stays until somebody answers or closes it**, such as Trust & Run, and so does an error with buttons. They used to go after some seconds, and what waited for the answer never ran. A new start takes away what the one before had to say.
- The other notifications stay as long as they should. The faster the screen was, the earlier they went, after three seconds in place of eight at 144 Hz. The time doesn't count while the pointer is on them or another program is in front.
- A notification from the list of the bell has its buttons again.
- The first letter typed into a new PowerShell isn't lost any more when the PC is busy.
- A terminal finds the programs that Hex finds, such as those of an environment that was active when Hex was started, and `hidl` by its name.
- A breakpoint that works has its color in the list of breakpoints too. It was grey there until the program was started again.
- While a program is paused, the values behind a line use the whole room to the right of it, and no lone dot stands behind the first one.
- Only what has the keyboard shows a caret. The text used to show one too while you typed into the terminal, the Debug Console or the palette.
- Tabs near the buttons at the right end of their row can be clicked, closed and dragged. With an editor of half the width that could be all of them.
- A tab that is dragged along its row and brought back to where it was taken is in its old place again. It stayed one place further on.
- An editor that is split keeps the caret in both halves. The one that was left used to go to the first line.
- The gear at the lower left stays in its corner when the panel at the bottom opens.
- Models and prefabs show their textures on their cards in Assets and in the tree. One whose colors come from a texture was grey there, and a dark one is easier to see now.
- Nothing stays highlighted, and no card stays open over the code, when the pointer leaves the window.
- **What is added to a 3D scene stands on what is in the middle of the viewport:** the ground, a terrain or a table, by its own lower edge. That goes for the menu for new entities and for what is dropped from Assets. A lamp hangs 2.5 m above it, and a river or a path lies on it with all its points. Things used to stand in the air or inside a hill.
- The menu for new entities and the list of components have first what begins with the typed letters. `rain` finds rain, and no longer the yard terrain.
- The brush says where a plant field ends, and a click there makes the field larger. It used to paint nothing without a word.
- The textures of a model are folded below its card in Assets. A click on their number shows them.
- New grass in a scene with a terrain keeps off painted paths, bridges and the bed of a brook. It begins with `grows_on: base`, and in a scene without a terrain it still grows on everything.
- The text of tooltips is sharp on a screen above 100 %. It was coarse there, with colored fringes.
- The names in the Inspector have a column as wide as the longest one needs, and one that is still too long is cut in its middle.

### Known faults

- A brook, a river or a path that is added while a block on the ground is in the middle of the viewport keeps the height of that block and floats above the ground. With the ground itself in the middle it lies right.
- Zsh, Fish and the shells of WSL don't tell Hex yet where a command begins.
- An editor can be split into two halves, not into more.
- Folders from strangers with a `.git` inside shouldn't be opened yet.

## Release 15, 26 December 2026

### What to know first

- **Layouts say `if` in place of `when`.** A project whose layouts still have a `when` has errors until they are changed, and the Problems panel names the place. [The change log of HIDL](https://github.com/bogzxo/hidl/blob/master/CHANGELOG.md) has all the words that are new for scripts.
- **At the first start of each 3D project all models are cooked again once,** with the textures that have holes, such as leaves. Where there are many trees that takes several minutes. The loading screen says that models are being prepared.
- Hex 15 needs the `hidl` of release 15, which comes with it. Whoever has set a path to another `hidl` in the settings takes the new one there.

### New

- **Markers:** M in the 3D viewport puts down a place that a game needs and nobody sees, such as a start, a checkpoint, a kill zone or a place for a sound. These four work without a script. Further kinds have an icon, a color, a shape and values of their own. The panel Markers at the bottom lists all of them, for the open scene or the whole project, and says which ones stand in a wall, below the ground or in the air, and puts them right.
- **Play From Here** in the menu of an entity, or Ctrl+F5, begins the game with the player at that place. Nothing is written into the scene.
- **Tags** are shown as chips in the Inspector. A new name for a tag goes through all scenes, prefabs and scripts, and one Undo takes it back.
- **What scripts and scenes of release 15 have** is in the Add menu, the Inspector and the suggestions: things that break, figures that walk and find their path by themselves, cutscenes, the lens of a camera and the colours of a scene.
- The player's character that Hex puts into a scene steps to both sides and walks backwards, and catches itself when it is pushed.
- **Preview tabs:** a click in the file tree, on a search result or on a change in Source Control opens the file in one tab, which the next click takes over, so that looking through a folder no longer leaves a tab for every file. Its title is in italics. It stays when you write in it, double-click it, drag it, pin it or choose Keep Editor with Ctrl+K Enter. The settings can turn this off.
- **Linked editing:** whoever renames an opening tag in HTML, XML, Vue, Svelte or JSX renames the closing one with it, and the other way round. The settings can turn it off.
- **Lists and comments continue:** Enter in a Markdown list begins the next item, with the next number or an empty checkbox, and Enter in an empty item ends the list. Tab moves the item in. In code, Enter goes on with a documentation comment, and with an ordinary one that it cuts in two. Shift+Enter starts a plain line, and the settings can turn it off.
- A web address that is pasted over selected words in Markdown becomes their link.
- The search in files can keep to the open files. Its switch is in the box of the files to include, and Alt+O turns it.
- Cut, Copy and Paste are in the Edit menu, with Copy with Syntax Highlighting for mails and documents. Remove Brackets takes a pair away and leaves what is between.
- Files in the search results have their icon, and the folder is behind the name.
- A right click in the terminal opens a menu with Copy, Paste, Select All, Find, Clear and what can be done with terminals and panes. A right click on a tab of the terminal opens a menu at the pointer too. Whoever sets a right click to paste gets no menu, there it copies and pastes as before.
- Reopen with Encoding and Save with Encoding are in the command palette too.
- The settings have a speed for scrolling with the middle button.
- **Unicode highlight:** characters in code that can't be seen or that look like others, such as a Cyrillic a or curly quotes from a web page, are marked. Resting the pointer on one says what it is and replaces it, and a command does it for the selection or the whole file. The settings can turn the marks off.
- **Images in Source Control:** the change of an image is shown as two images, side by side, with a line to swipe or with the pixels that differ marked. Two images of the file tree are compared the same way.
- **Split Editor Down** puts the second editor below the first one, with Ctrl+K Ctrl+\. The same command again goes back to one editor, and Split Editor turns the two side by side.
- **Run Selected Text** in the Terminal menu runs what is selected in the code in the terminal, or the line with the caret. The keyboard stays in the code.
- **Permalinks:** Copy Permalink to Line in the Git menu copies the address of the selected lines on GitHub, GitLab, Bitbucket, Codeberg or SourceHut, at the commit you have, so that it shows the same lines for good. Open Permalink to Line opens the page. Hex says when the commit isn't pushed yet or the file has changed since.
- **Ctrl+click** on a name goes to where it comes from, and on an address it opens the page in the browser. In Markdown it opens the file or goes to the heading that a link names. What a click would lead to is underlined while you hold Ctrl.
- F12 on a definition itself lists where the name is used, if there is a language server.
- **Go to Last Edit Location:** Ctrl+K Ctrl+Q leads from anywhere to where you wrote last, and once more to the place before that.
- **Auto Save on Focus Change** saves when you go to another tab, another part of the window or another program.
- **Subwords:** Ctrl+Alt+Left and Ctrl+Alt+Right stop at each part of a name such as `oneTwo` or `one_two`. The command palette has more that select and delete up to there.
- **Renamed files:** when a file or folder gets another name or place in the file tree, the imports that name it follow, if its language server can do that, as those of Rust and TypeScript do. Hex says what it changed, and one click takes it back.
- **Folding without a language server:** Python, YAML, Lua, Ruby, HTML, XML and shell scripts fold by how far in a line begins, Markdown by its headings, lists and code blocks, TOML and INI by their tables, and a patch by its files. Arrays in JSON fold too. What is between `#region` and `#endregion` folds in every language. New commands fold all regions, all comments or the selected lines, with the keys of VS Code.
- **Search over several lines:** `\n` in a regular expression goes over the end of a line, in the open file and in the search in all files. In the replacement `\n` is a new line and `\t` a tab. Several lines that you paste into a search box become such an expression.
- **Tests of HIDL one by one:** each `test_` function of a script is a row of its own in the Test Explorer, which can be run and debugged alone. A test that plays in a scene names the scene, and a failure leads to the line where it happened.
- **Type hierarchy:** Show Supertypes and Show Subtypes in the Go menu list what a type is made from and what is made from it, row by row like the calls of a function, where the language server knows it.

### Better

- Selecting several files in the file tree with Ctrl or Shift no longer opens each of them.
- Italics in the terminal and in Markdown are as sharp as the upright text.
- Of two editors beside each other, each file is on its side again after a restart.
- A change of a file that is no text, such as a model or a sound, says how large the file was and is. It was shown as text before.
- The code before an `else` folds without hiding the line with the `else`.
- What you folded in a file is still folded after a restart.
- Up and Down in a search box bring back what you searched for before, also after a restart. F3 goes on with the last search in every file, not only in the one where it began.
- Alt+Enter in the find box selects all matches at once, each with a caret of its own.
- A replacement with a regular expression means the same in the open file and in all files, and `\u$1`, `\U$1`, `\l$1` and `\L$1` write a group with large or small letters.
- Down in the search in files goes on to the results and begins with the first one, which it skipped before. Enter opens a result, and Up from the first one leads back to the box.
- A full terminal shows its prompt and what you type. The last two rows of the terminal, of Problems, Output, the Debug Console, the Outline and Quick Note were below the edge of the panel.
- Escape in a menu of the terminal or the editor closes the menu and nothing else. It also took a selection away or reached the program that runs in the terminal.
- Escape while a slider or a number is dragged puts the old value back.
- A test that ran has a check mark or a cross beside its line. It was an empty box before.
- Lists to choose from are only as tall as their rows, and the lists of languages and encodings no longer hold commands of the palette.
- The commit message has one frame and not two.
- Lines that a comparison hides are only announced by the bar between them.
- A rig file that Git or another program changed counts at once, in the scene and in a game that runs.
- Save All asks when a rig was changed in the Rig Editor and as text, also while the disk is busy.
- Source Control follows a switch, a commit or a pull sooner, since Hex starts two git programs for that and no longer eight.
- A branch that has the name of a tag can be checked out, merged and deleted.
- The terminal asks before it pastes several lines into a shell that would run each of them at once, such as PowerShell. The settings can turn that off.
- The setting for pasting into the terminal with a right click does so. It had no effect before.
- The first terminal has the settings of the terminal at once, such as the size of its text, its colours and the shell to start. They counted only after one of them was changed.
- The distributions of WSL are in the list of shells.
- A terminal keeps its shell. After a restart, in a split and when it was started again it had the usual one.
- Coloured errors, warnings and addresses in the output of the terminal can be turned off. The setting had no effect before.
- A path in the terminal that lies on another computer is only a link when its folder is open in Hex, so the terminal no longer waits for that computer.
- A file is given to its language server once when Hex starts. Some servers got it twice and checked it twice.
- A double click on a file in the file tree puts the keyboard into its text. After a single click it stays in the tree, where F2 renames the file and Delete deletes it.
- Auto Save also saves a file that you leave before its pause is over. It stayed unsaved until you came back. With Auto Save on, closing such a file asks nothing, unless another program changed it.
- A closed file that opens again with Back, Forward or Reopen Closed Tab has its errors and suggestions again.
- Import VS Code Settings brings over the keys of about 230 commands, and a key that you took away in VS Code is free in Hex too. It knew 60 commands before.
- Hex takes the newest version of a module by its number, so 1.10 comes after 1.9.
- When `hidl` is missing, Hex says that it comes with Hex and what to do.

## Release 14.2, 26 December 2026

- Opening a Markdown file, a hover card or an answer of an agent no longer ends Hex when a code block in it has an arrow, three dots in one character, a no-break space or another character of several bytes.
- A game that shows such code no longer ends either, neither in Hex nor when it is published.

## Release 14.1, 26 December 2026

- A paste into the terminal no longer carries control characters. Only the text, its tabs and the ends of its lines reach the shell.

## Release 14, 26 December 2026

### What to know first

- **Dawn is called Code and Dusk is called Terminal**, in the switch at the top, the menus, the guide and on the command line. The command palette finds the commands by the earlier names too. Shortcuts, settings and open tabs stay as they are.
- **`keys.hor` is changed once at the first start.** It names a command by its id now, such as `file.save`, and no longer by its label. The file as it was stays beside it as `dawn_keys.before-14.hor`.
- Fetching in the background and the blame in the line are off until you turn them on in the settings.
- **Components and fields of games have new names,** those that other engines use. [The change log of HIDL](https://github.com/bogzxo/hidl/blob/master/CHANGELOG.md) has the table, and the Problems panel names the new word for each old one.
- About fifty settings never had an effect and are gone from the Settings window. A file that holds them keeps them.
- What Hex remembers about its panels no longer gets into your settings file.

### New

- **Merge editor:** both versions and the result are real code editors, with colours, line numbers, Undo and Find. Conflicts in the text have their colours and a button for each answer.
- **Rig Editor:** a double click on a model shows its bones, the colliders of its ragdoll and the limits of its joints. Colours say which bones were found and which are missing, and a click maps a bone by hand. What you change goes into a file beside the model, such as `giant.rig.hor`, and counts for clips, IK and ragdolls.
- **Several windows:** New Window, Open Folder in New Window, Open Recent, Close Folder and Full Screen are in the File and View menus. The windows no longer overwrite each other's session.
- **Git:** a repository can be cloned. Commit, Stage, Unstage, Discard and Open Changes are commands. The commit message is a real text field with several lines and the messages you wrote before. When Git refuses something, Hex says why and lists the files that are in the way.
- **Column selection:** Ctrl+Shift+Alt and the arrow keys select the same columns of several lines, and a mode in the Edit menu makes every drag do it.
- **Snippets:** Surround with Snippet puts one around the selected lines. Snippets of VS Code work with their variables, choices and transforms.
- **Comparing:** what is the same in both versions is level, and the words that changed have a colour of their own. Between the two sides each change has buttons that stage, unstage or revert it alone. Whitespace at the ends of lines can be ignored and unchanged lines can be collapsed. The text on the screen can be compared with another tab, a file or the clipboard.
- Selections can be formatted, ranges fold by level, and breadcrumbs can be hidden. F7 goes to the next place where a symbol is used, and Go to Declaration is a command.
- Go to Definition works without a language server, from the declarations that Hex finds in the project.
- **Organize Imports and Fix All** are commands, and the settings can run them before each save, like formatting.
- Files in an encoding from before Unicode, such as Windows 1252, are opened, searched, compared and saved as they are. The status bar has Reopen with Encoding and Save with Encoding.
- A rename reaches files that aren't open, and one Undo takes all of it back.
- Language servers can ask questions and make edits by themselves. Both appear as a card.
- Files dropped on the file tree are copied into the folder under the pointer.
- The taskbar names the file and the folder of each window.

### Better

- A tab stays when another program deletes its file and says that the file is gone. Saving brings it back.
- A file opens in its own tab when only a comparison of it is open.
- Close Saved Tabs closes the tab in front too, and the command palette puts the closest name first.
- Without the minimap the scroll bar shows where the changes, finds, warnings and errors of the file are.
- A comparison follows what is staged and committed, also by another program.
- With several cursors, suggestions come up and are written at every cursor, and so are snippets.
- Tabs in a text reach to the next tab stop, so columns that are aligned with them line up.
- Quick fixes and refactorings of servers such as rust-analyzer work, which prepare an edit only when it is chosen. Before, Hex said that the server could not prepare the fix.
- Format on Type works. Format Document takes the indentation of the file and not that of the settings.
- Sliders and colours of the layout designer change the layout while they are dragged, and one Undo takes the drag back.
- A new game opens with its scene in the Engine workspace.
- A script that is added to an entity brings the components it expects, in one step of Undo.
- The player character's jacket closes at the armpits.
- The debugger's words fit Rust, C++, C# and Python and no longer speak of a game there.
- The status bar and Go to Line count letters and not bytes.
- The list of breakpoints names the line that the debugger took.
- The command palette has everything that the menus have.
- Texts, menus and the guide use the terms of other editors and engines.

## Release 13, 26 December 2026

### What to know first

- At the first start of each 3D project the models are read again once, and plants that sway in the wind are cooked again. With large trees that takes several minutes. The loading screen says that models are being prepared.
- **The terminal has no plugins of its own any more.** An extension of Hex can do what they did. Whoever has plugins is told once by name, and their files stay where they are.
- **The extensions for Antigravity, Claude Code and Codex are gone.** They never worked in this Hex. The Agents panel talks to the same programs by itself.
- **The converter for the oldest form of HIDL is gone.**
- Hex asks once for each folder whether it is trusted, before language servers, tests, notebooks, agents, games or tasks start from it. Folders from strangers with a `.git` inside shouldn't be opened yet.

### New

- **Git:** branches, tags, merge, rebase, cherry-pick and stash can be reached from the status bar, the Git menu and the command palette. A merge or a rebase that stops can be finished or aborted. Nothing that loses work goes without a question. A commit with nothing staged asks whether to take all changes.
- **3D editor:** the Add menu has weather with wind, rain or snow, lakes, pools and rivers. Water has handles for its size, and a river has handles for its points and its width. The Inspector shows the numbers that the engine works out, such as the mass of a body.
- **Layout designer:** a layout is shown on the screen that it is made for. A title bar can hold other parts.
- **Test Explorer:** it finds the tests of HIDL, and Run All Tests runs the tests that it lists.
- **Language servers:** the status bar shows what a server is doing and how far it is.
- The Values panel shows what the HIDL server knows about a file.
- The four Solstice themes with another accent can be chosen.

### Better

- A mistake in `settings.hor` or `keys.hor` costs only its own entry. A notice names the line and opens it, and Hex never writes over such a file.
- A change in the Settings window is written at once.
- Adding a player character with a script of its own no longer breaks the project.
- What the Add menu makes in a prefab goes below its root, so the prefab can be loaded.
- A script that is saved while the game starts reaches it.
- When a game stops at a mistake, the debug panel opens and says in a sentence what is wrong. The line is in the middle of the code. The game can go back tick by tick from there and go on.
- With two projects open, autocomplete, rename and the layout designer no longer take the answers of the other project's language server.
- The code doesn't move under the pointer during a drag, and a drag ends with Escape, a question or a change of the tab.
- The player character has no holes in her clothes any more when she falls.
- A folder without settings of its own gets no file for them.
