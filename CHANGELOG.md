# Change log

What is new in Hex, and what somebody who works with it has to know when they take a new version.

## HexRS 5.0, release 18

### What to know first

- **Hex has a new title, HexRS, and a new mark,** a sun over the water. You see it at the top of the window and in the start menu. Everywhere else Hex is still Hex, and the program file is still `hex-ide`.
- **Your settings come along by themselves.** At its first start this release copies what an earlier Hex kept, that is settings, keys, open files, unsaved text, notes, extensions and installed tools, from `%LOCALAPPDATA%\HexRust` to `%LOCALAPPDATA%\HexRS`. On macOS and Linux the folders have the same names in their usual place. The old folder stays as it is, and an earlier Hex goes on using it.
- **Help: Release Notes** is **New in Hex** and shows this page.
- **Tests of HIDL are sentences,** `test "the gate opens" { … }` with `assert` in it. The Test Explorer, the marks beside the lines and **Run All Tests** know only that form, a function whose name begins with `test_` is an ordinary function now.
- **A number has its range behind the type,** `speed: f32 in 10 to 600 = 180`, and the slider in the Inspector goes over it. An end can be another field, as in `current: int in 0 to max = max`, and the slider and the default follow what the scene has for `max`. `@range` is gone from HIDL.
- Devices isn't part of 5.0, linking computers comes back once it is built with real pairing and encryption.
- **It takes the place of Hex 4.** Once it has run, the earlier program, its modules and its shortcuts are removed. The settings that both know come along at the first start. Keyboard shortcuts don't yet, an import is planned for 5.1. Keys of AI services, chats and extensions don't, so sign in again. They stay in the folder of the earlier Hex, with everything else that its installer didn't put there.
- **The three sample games are a module of their own.** Hex no longer has them in the program. Without the module a game that was opened before still opens, in the copy that Hex made of it.

### New

- **A new player character.** New projects have a much more realistic woman as their player, in a leather jacket, jeans and boots, with a long ponytail and a face, hands and hair that hold up from close by. She blinks, can smile and open her mouth, and has a more natural walk. Her feet don't slide when she walks, steps to the side or goes backwards. She has the same bones and clips as the figure before her, so scripts work with her as they are. A project that you have already keeps its figure. To change it, copy `figure.glb` and `figure.license.txt` out of `models` of a new project into yours, and for the blinking the line with `play_layer` out of `scripts/PlayerController.hor`.
- **Import clip takes faces along.** A clip from another file moves eyelids, brows, lips and jaw as well, and hair or cloth, wherever your character has a bone of the same name. Until now it was only the body, and nothing said so. If the file moves bones that your character doesn't have, the panel names them and says how many came along. The new character has a bone `Face` that holds her whole face, so one clip plays on it while she walks.
- **Agents work with the tools of Hex.** In Agentic, Claude Code, Codex and Antigravity, or a model on your computer, find names and references, change code and see at once what that broke, run tests, look into a program with the debugger, go back in time in a running game, press its keys, take screenshots and measure it. Going back in time, input and screenshots are for games in HIDL, the rest works for every language that Hex has tools for, only Java has no debugger yet. Hex starts the programs as you have installed them and never signs in for you. `docs/agents.md` says what Hex passes on and to whom.
- **Hex comes with two skills for agents,** one for HIDL and one for games with Horizon. An agent in Hex knows them from the start and reads them when it needs them, without a file in your project. **Agents: Add Agent Skills to Project** copies them there for agents outside of Hex.
- **An agent can hand out work to other agents.** They stand below their chat with a menu of their own, up to eight work at once, and fewer when the computer is short of memory. None may do more than its chat.
- **Everything an agent changed can be taken back,** a line, a file or a whole turn, also what its commands changed. If somebody else changed the same file since then, nothing is overwritten and Hex says why.
- **The license of a model goes with the game.** A text such as `figure.license.txt` beside `figure.glb` is put into the folder `licenses` of a published game. The new player is under the MIT License and brings hers.

### Better

- **A large 2D scene stays quick in the Engine workspace.** What is out of sight isn't drawn, and a scene that stands still isn't drawn anew each time the mouse moves over it.
- **A search says what it left out.** Files over 4 MB and files that can't be read are counted below the hits, such as "2 files over 4 MB not searched", with a button that searches the large ones too. The question before Replace All says when there are more hits than the 20,000 that are listed. The list of symbols says the same of files over 1 MB, below what it found. Everything in the panel can be reached with the keyboard: Left and Right close and open a file, and Up from the first line goes back to what you search for.
- **Search and Quick Open know files with any ending,** such as `main.zig`, `Justfile` or `.prettierrc`. They only had the endings on a list before, and nothing said that a file was missing. Images, archives, programs and other files without text stay out of the search.
- **Buttons and messages say the keys that you have set,** such as those of Quick Open in the title bar, of Run and of the switch between a text and its preview. They went on naming the ones that Hex comes with.
- **"No problems" is only said of a file that was checked.** Problems tells whether a language server has looked at the file, is about to, or can't, with the reason and a button for what helps, which is to trust the folder or to set a server up. A script of HIDL whose types can't be checked yet names the script that is in the way.
- **Problems shows what HIDL says itself,** such as "Expected int, found text". It used to replace that with a general sentence that was the same for every mistake about types.
- **An older commit is found as well.** Source Control lists the newest 350 commits, and its search used to act as if there were no others. It says now how many it has looked through, and **Search Older Commits Too** goes on. A hash, short or whole, finds its commit however old it is.
- **A commit opens under its name,** with its short hash and its title on the tab, where every one used to be **Untitled**. A click on the next commit takes the same tab until you pin it, and a click on one of its files compares that file with the commit before.
- **The empty list of tests names every language it knows,** JavaScript among them.
- **The card of Interactive Rebase leaves the rest of the window alone,** so you can look something up in between. Each commit has its actions in a menu and on a key, Alt with the arrow keys moves it, and **Reword** has a field for the new message.
- **Source Control, the debugger, the tests, the Explorer and a merge can be used without a mouse.** Tab goes from part to part, the arrow keys go through the lines and Enter does what a click does. Right goes from a test that failed into its reason with the links and buttons there, and Escape goes back. In a comparison Alt+F6 goes to the other side.
- **Run Task opens the same list as every other choice,** by group, with the command and how each task last ended. What you type finds the command and the folder too, and the last row leads to where the tasks are written. Tasks with a name in quotes, such as `"tests again"`, are in it too.
- **Several files go together in the Explorer.** Shift with the arrow keys chooses them, and they are dragged into another folder at once.
- **Quick Look shows more of a file,** up to 128 KB in the colors of its language, and an image is there itself, also an HDR one, where only its size was. It stands in the middle of the window, where it used to be in the lower right corner, and has buttons for the file above, the file below, Open and Close.
- **A rounded number says so.** Beside the code and over a name, 3.99999 is `≈ 4.00` and no longer 4, and 3.9972668 is 3.9973.
- **The debugger doesn't call a file gone that never was there.** If a program names a file that Hex can't find, the status bar says which one, and the file you are in stays open.
- A folder with nothing but a `package.json` offers the tasks of Node.
- **Published games no longer record history.** Recording starts when Hex or a debugger launches the game. Time Travel History, Snapshots and the presets Release and Testing are gone from **What You Publish**, and **Debug Flag** sets `profile.debug`.
- **Shorter context menu in the Explorer.** Copy Relative Path moved to **Copy Path**, Open in Terminal and Show in Explorer to **Show In**, Select for Compare to **Compare**. The menu of the empty area contains the view options, with check marks for **Hidden Files** and **As a Solution**. Cut, Copy and Paste show their shortcuts, also in the editor.
- **The level of detail of the 3D viewport can be set again.** Its three sliders had lost their button. They are in the menu of the view modes, under **Level of Detail**.
- **Integrated layout designer.** Code, Both and Design are a switch at the right end of the tab bar, F7 cycles through them. Hierarchy on the left, Inspector on the right. In narrow windows both open over the canvas from the toolbar. The canvas supports full keyboard navigation.
- **Grouped Inspector for layouts:** Text, Values, Layout, Appearance, Conditions and Motion. A dot marks properties set in the file, Reset to Default removes them. Text expressions are editable, with the evaluated result below. Edits apply as you type and undo in one step.
- **Live preview for layouts in trusted folders,** without a prompt per file. **Static Preview** in the overflow menu runs no code. The status line shows the active mode, syntax errors and the reason an edit was rejected.
- **Moved commands of the layout designer.** Debug and Run are the green button in the tab bar and in the palette. Align, Group, the checks and Rename Language Key are in the **Layout** menu and in the overflow menu. Reload Layout Tree is removed, the designer reloads changed layouts automatically. The 14 entries of the **Layout** menu without a function now work.
- **Rename says where a name is used** by file, with every place in its line marked, before anything is changed.
- **A save in the Time Machine has a menu,** with **Compare with the File** and **Put Back**.
- **Turn Off All AI Features had no effect.** It now stops agents, predictions and AI edits at once, and your chats stay on the disk. The switch stays on when you reset all settings.
- The server for agents runs only while an agent works.
- **A file that changes on the disk while you type in it** gets both changes when they are in different lines, and yours stays unsaved. Hex only asks which one to keep when both are in the same lines, and it says which agent it was.
- **Trust in a folder is kept at once.** It was only written down when Hex was closed in order.
- **The start screen shows what you worked on last.** The large card is your last project, with its scene or the lines you were at, what was open and how many changes Git had, and Enter goes on with it. The next three stand below it. Hex keeps one small image and a few words for each of the last projects in its own folder, and **Remove from Recent** in the menu of a card takes them away.
- **The menus are in order, and they say how things stand.** What belongs together is in a menu inside, such as **Lines** and **Cursors** in Edit or **Stashes** in Git. An entry that can't be used says why at its end, such as "no repository" or "nothing is paused". Others say there what they are about: how many commits Push has, which branch is checked out, how large the interface is. The keys are always those that you have set, and what only makes sense at times, such as the next conflict of a merge, is there only then.
- **The menus go with the keys alone.** Alt goes to the menu bar, and Alt with a letter opens a menu. Then each entry has a letter underlined that starts it. In the terminal Alt stays with the shell. In a narrow window the menus that have no room are behind three lines at the end of the bar, each as a menu inside. One Escape closes a menu that was opened this way, which took two.
- **Where things in the menus went.** Settings, Keyboard Shortcuts and Extensions are in File itself. The paths of a file, Compare with Saved and Time Machine are in **File, This File**, and the ways to close tabs in **File, Close**. What was in Selection is in **Edit, Select**, **Lines** and **Cursors**, and Rename Symbol is in Edit too. Who calls a function is in **Go, Call and Type Hierarchy**, changes and bookmarks are in Go. Building and tasks are in Run. Word wrap, the minimap and the like are in **View, In the Editor**. The menu of the text has only what belongs to the place you clicked, the rest of it is in Edit.
- **Some commands are in the palette only** (Ctrl+Shift+P): Refresh Explorer, Refresh Source Control, Open Sample Project, Toggle Compact Title Bar, Copy Call Stack, Pull (Rebase), Toggle Diff View Mode, Open in Engine, Your First 3D Game and Writing an Extension.
- **Some entries were written but no menu showed them.** Cut, Copy and Paste, what the editor shows, Publish, Time Travel and the four views of Agentic are there now.
- **Questions are asked in Hex itself,** no longer in a message box of Windows, so they look like the rest, follow the theme and go with the keys: Tab and the arrows choose, Enter takes the marked answer, Escape leaves everything as it is. When something can't be undone or runs a program you haven't looked at, Enter is the careful answer and no button stands out.
- **When another program changed a file you have unsaved text in,** the question says how many lines are yours and how many are different on the disk. You can compare the two before you decide, keep yours, take the file or save yours under another name.
- **New Project starts with the language,** then the project type. The page lists the created files, the run command, the tests and the options. Search finds languages, project types and stacks. **Other Language** at the end of the list creates an empty project. The option **Agent Skills** copies the skills for HIDL and Horizon into a HIDL project, for agents outside of Hex. If a toolchain is missing, the page says so and offers to install it. Existing files are never overwritten: a folder that isn't empty is rejected with a free name as an alternative. A failed attempt leaves no files behind.
- **Project names can contain spaces, apostrophes and Unicode,** such as "Ada's Yard", "Café Solstice" or "日本の庭". The name is the window title of a game. Folder, files and namespace use an identifier derived from it, `AdasYard`, which is editable below the name. Previously such a name created an invalid `project.hor`.
- **Hex Extension is a project type** under HIDL. It contains a command and a test. F5 runs it in the current Hex and reloads it after each change. It starts with Hex once you trust it in Extensions. **Open Extensions Folder** is in the palette.
- **HIDL templates include passing tests.** Games are tested headless. Window size and permissions moved from New Project to the project configuration.
- **Publish shows package size, contents and checks before the build.** Each platform lists its estimated size or what it requires, such as a module or Hex on that platform. Checks list missing assets, script errors and performance warnings, with a link to the line. The build shows each step with its duration and continues in the background when the window is closed.
- **The Engine workspace without a scene offers the one the game starts with,** beside new scenes. Without a folder it offers a new game or the folder of one. The sample games are in New Project and in the list of scenes.
- **A scene has its preview behind a switch at the tabs.** **Preview** shows it beside its text and stays as you left it in each project. It is off at first, and the guide no longer says otherwise. 3D scenes are drawn as the Engine workspace draws them: drag to turn, turn the wheel to zoom, and click something to go to its lines. The edges of the card make it larger. While the text can't be read, the card says that it shows how it was before.
- **Quick Note** (Ctrl+K N) is a card like the preview of a scene. Its upper left corner makes it larger, and the places you cite have their buttons below the text.
- **Text, Both and Preview stand at the right end of the tabs** for a Markdown file, and **Text** and **Table** for a CSV or TSV file. The bar that covered the first lines of the text is gone. F7 goes back and forth in both, and a table no longer has to be asked for in the palette.
- **The status bar is green only for a file that something has checked.** Otherwise it says "Not checked", its tooltip says why, and a click leads to the list of problems, where it can be set up. Without a folder it says nothing about problems.
- **The buttons over the 3D viewport stand on two plates,** what you work with at the left and how the scene is looked at on the right. The quality of the viewport has a menu there, which leaves the scene and the game as they are, and the sun has the light to work in. The camera has the sides to look from, with their keys. **Realtime** is in the menu **Lit** now, and **Arrange** is there while several things are selected.
- **The axes are in the corner of the 3D viewport.** A click on an end looks from there. At the lower left is how many triangles are drawn, and the button with the chart shows the rest.
- **The lists of the Engine workspace say how things are.** Culling and the debug views have a check at what is on, where one had to read "off" as "is on". Keys, axes and counts stand at the right end, and a screen reader reads all of it.
- The icon of a view closed the side bar when the tests were shown over that view. It shows the view now, and a second press on **Tests** closes them like the others. The icons are one stop for Tab, and the arrows go through them.
- A table keeps the colors of the theme when you change it, and its cells lie on the same ground as the text.
- **Search results that are opened as one text look like the files they are from.** Each piece has the name of its file over it, which opens the file, the numbers that its lines have there, and the colors of its language. They are called Excerpts now, and the palette finds them as Multibuffer as well.
- A line of an excerpt that got into the line with the name of its file is no longer deleted from the file by saving, and neither is an empty line at the end of the last excerpt.
- The script of the player in the sample Super Solstice is called `HeroController` now, and its scene `Level1`.
- **The first lesson has one script from the start to the end.** The start screen, the card with its steps and the game itself all name the same number, `jump_velocity`.
- A missing language server or debugger is no longer said with a green check.
- **Extensions say what they are for before what they may do.** The list has yours, those of the folder and those that come with Hex, and the page beside it has the settings, the commands with their keys, the tools for agents and, in plain words, what the extension may do. Each part of one can be switched off for itself. What belongs to another place is named there, so a search for "claude" leads to the agents in the settings.
- **Languages and Tools is one window for all languages,** in the palette and at "Not checked" in the status bar. For each language it says what runs, checks, debugs and formats it, which version is there, and what is missing, with the command that installs it. You can copy that command or let Hex run it, see what it writes, and stop it. Several wait in a line. It replaces the window that only set up a language server.
- **Python uses the environment of the folder.** If there is a `.venv`, F5 runs the Python in it once you trust the folder, and what belongs to the project, such as debugpy, is installed there and not for the whole computer.
- **Performance Overview is a small card in the lower right corner** that stays open while you work, until you close it or press the mark in the title bar again. It shows the last 70 frames with the line of 16.7 ms, the slowest of them, and what Hex and each program it started hold in memory.
- **The HIDL Reference has everything a script can use,** names and chapters, with what each takes and gives, an example of the guide and what goes with it. It is written from what the checker itself uses, so it says the same as the errors. A button writes the example into your script. The old one had nine entries.
- **F1 on a name in a HIDL file** opens the reference at that name. Elsewhere it opens the palette as before, and Ctrl+Shift+P does so everywhere.
- **About Hex says what a report of a problem needs,** the version, the system and the graphics card, and one click copies it. The licenses of what others made are there too.
- **"This computer" and "Windows" were the same place in Publish** and are one now, called Windows, Linux or macOS after the system you are on.
- **The first steps show one at a time,** the next one that isn't done. A right click hides them. Interface size, the keys of Visual Studio and the background process are chosen in the settings. The button **New Layout** did nothing and is gone.
- **One list finds everything.** Ctrl+Shift+P looks through commands, names in the code, files and settings at once and says how often what you typed stands in the text of the files. Ctrl+P opens the same list with files first. While nothing is typed it has what you used last, the open files and what fits this file. Of each kind the best few are shown, and **35 more commands** or the like opens the rest in its place. A setting that is chosen opens in Settings. The signs `>`, `@`, `#`, `:` and `?` narrow the list as before, and a calculation begins with `=`.
- **Rename Symbol comes first while the caret is at a name,** before Rename Branch and others that fit as well. "Refactor" finds the code actions, and "call hierarchy" finds the calls that come in and go out.
- **A theme shows itself once you go to its row** with the arrow keys or the pointer, and Escape brings the old one back. It used to change with each letter that was typed.
- Lists of languages, encodings, line endings, themes, branches and notifications, and the questions of the terminal, look and work the same. The row that is set now says **current**, and the list opens at it. Ctrl+Up and Ctrl+Down go from one group to the next.
- **A folder of models fills with thumbnails by itself.** They are drawn from the files as they are, those on show first, so they no longer wait until each model is prepared for the renderer, nor until the scene is loaded. Hex keeps them in its own folder, and the next time they are there at once. The project gets no files for it.
- **The numbers of a 3D scene have their units,** such as m, m/s, degrees and percent, and most of them a slider that goes over the range that makes sense. A value can be typed beyond it, and in another unit of the same kind, such as `40 cm`. The time of day is a clock.
- **The viewport says what a scene is waiting for:** meshes, textures or shaders, how many are left and about how long it takes.
- **The handles of a river, a road or a path stand on it,** and no longer at the origin of the entity, which can lie far away.
- **The status bar says things in words:** "2 errors", "Line 64, column 33", "main, 3 changes", what is selected and how many entities the scene has. The bell is there once a notification went away without being read.
- **The Explorer says more and shows less.** A changed file has the number of lines that came and went, a new one says so, and one with errors says how many. A folded folder says how much is in it. With only one folder open its files begin at the top. The search, and a plus for a file or a folder, are in the head. What else there is for the whole tree, such as Collapse All, Refresh and Show Solution, is behind the three dots that come up under the pointer, and in the menu of a right click below the files.
- **The menus of the Explorer and of Git go with the keys too:** the arrows, Enter and Escape. The color tags of a file are in a menu of their own with their names.
- The name of a new file is typed where the file will be, and no longer at the end of the tree.
- **The Outline and the Time Machine stand below the files,** each folded into a line that says what the caret is in and when the file was saved last. Ctrl+Shift+O opens the Outline and folds it again, and the tree stays in view beside it. Its button in the activity bar is gone. The Time Machine lists the saves of the file with the lines that came and went with each. A click compares one with what you have now, and **Put Back** takes it.
- **The list of completions has one plate with its card,** and a line at its foot that says which key takes an entry, which one shows more and how many there are. The letters that were typed stand out in each name, and the rows no longer move when a longer text comes beside them.
- **The card over a problem says what is wrong in a line of its own,** then what the compiler adds with its code, and who says so. When there is one sure fix, from Hex or from the language server, it is a button on the card. The card over a name says at its foot in which line it is defined and how many references it has, with the keys that go there and the one that renames it, and they work for that name while the card is up. A problem at a bracket or a sign has its card too.
- The row above the text says at its end how many errors or warnings the file has, or how often the function the caret is in is used.
- **Find and Replace stand in one card over the text,** both lines at once, with how many places there are. Enter goes to the next one, Shift+Enter to the one before, Ctrl+Enter replaces all, and Alt+Enter selects every place.
- **The search lists its results by file with the lines they stand in,** and replacing in all files says first how many places in how many files it changes. That question has no button that stands out.
- **Peek shows the code and the places beside it.** Alt+F12 opens the definition under the line and lists where its name is used, and Shift+F12 lists the references with the code of the one that is chosen. The arrow keys go through the list, Enter goes to a place, and Tab or a click goes to the code, which can be typed in as before. Who calls a function and what it calls are in the same list. The cross closes it as Escape does. The keyboard is in the list first, no longer in the code.
- An open peek no longer keeps the window drawing all the time.
- **F8 opens the card over the next problem** at its line, with its fix, and no longer says it in a notification at the corner.
- **The debugger's panel is one list.** At its top it says why the program stopped, and below that stand what changed since the last stop, the variables, the watch list, the call stack and the breakpoints. A heading says something while its part is folded. A value shows what it was before, and a double click or F2 changes it where it stands. Functions from outside the project, such as those of a library, are folded in the call stack. While nothing runs, the panel says what F5 starts.
- **Continue, the steps and Stop stand at the right end of the tabs while a program is debugged.** Going back, the heatmap and the breakpoint for errors are among them where the language can do it. The bar that floated over the code is gone. Whether the program runs, is paused or stands at an error is said at the left end of the status bar, in place of the colored line below the title bar.
- **Time Travel lies below the code.** It shows the time of a game or of a recorded run with a hand to drag, marks for errors and stops, and the graphs of the values you have pinned, each on a line with its name. The cross puts it away, and **Run, Time Travel** brings it back. The pinned graphs used to float over the code.
- **Why a value is what it is** stands on a card beside its line, with the statement that wrote it, the one before that, and a button that goes there.
- **Output shows what a game writes at once,** also when it never ends its line, as a script does that only uses `print`. The text came after some 4,000 letters, or with the end of the line.
- **The Output and the Debug Console are text like any other.** It can be marked and copied over several lines, paths and addresses in it are links, and it follows what comes as long as you are at its end. So the buttons Follow and Copy are gone. The channels of the Output are a row of buttons above it. What you ask in the console is in the colors of code, and the up arrow brings back what you asked before.
- **Tab goes from one field of the search to the next.** From the list of results it goes on to the editor.
- **The tests are listed by how they came out.** What failed stands first with what it said, a link to the line, and the buttons **Debug** and **Run Again**. A bar and the counts say how the whole run went, how long it took and how long ago that was. Projects and files have a row only where there are several.
- **A CSV file opened as a table is edited like a spreadsheet.** Cells are chosen in ranges, copied and pasted also from and to a spreadsheet, and typed over. Rows and columns are added, deleted and renamed in the menu of the right button. Everything can be undone, and the lines that nobody touched stay as they are in the file, with their quotation marks and line endings. It used to write the whole file anew with each cell.
- **A click on the name of a column sorts only what you see.** The file keeps its order until **Write This Order to the File**.
- The line between the text and its preview, between two editors, and the bar over a preview go with the arrow keys too. Text and preview one below the other can be given other sizes as well.
- **Notifications say first what it is about, then the reason, then what can be done.** Of several questions one is there at a time. What only tells something goes after five seconds, and not while the pointer is on it.
- **A question whether code may run says the whole path of its folder,** and none of its answers stands out. Ctrl+Shift+A brings the keyboard to it, where Enter is **Not Now** and the arrow keys go to the other answer. It used to say yes right away.
- **The row above the text always shows where you are.** In a narrow window the first folders make room for an ellipsis, where it used to leave out the name the caret is in. The arrow keys go along it, and Enter goes to a part.
- **Source Control is one list.** Its top has the branch with what is ahead or behind and the button that fits, such as Push. Below it are the message, what is staged, what is changed, stashes and the commits with their graph, all to be reached with the arrow keys. Whatever can't be undone asks in the line where it was pressed. The search field comes with Ctrl+F.
- **Discard All Changes leaves files that are new.** One of them among the others used to make the whole step fail.
- **A comparison says above each side what it is,** and has its tools at the right end of the tabs: the number of the change, the arrows, and Side by Side or Unified. The rest is behind the three dots, and Save is Ctrl+S as in any file. Stage and Revert stand at the change that is looked at. Lines that are the same are folded from the start, in a row that says how many there are. Whoever has changed that setting keeps it.
- **A merge is a tab, with both sides above and the result below.** Values that only one side changed are merged even when they stand in the same line, and a note behind the line says where each comes from. A conflict has a card at its line with what each side made of the value. Until it is decided your own line stands there. It used to be the line from before both changes. **Complete Merge** is at the right end of the tabs, and what was Accept All is **Take … for the Rest** behind the three dots. Escape no longer closes the merge.
- An open comparison or merge no longer keeps the window drawing all the time.
- **Problems is a list by file that goes with the keys.** Above it are buttons for errors, warnings and notes that say how many there are and hide or show them. At the line of a problem are its repair and the words of the compiler, and Ctrl+C copies it.
- **A terminal shows each command as a block.** The line at its left is green when it passed, blue while it runs and red when it failed. At its right stand when it began, how long it took and what it ended with. Under the pointer a plate offers to copy its output, to run it again, to fold it and, after a failure, to ask an agent. The command stays in view at the top while you scroll through a long output.
- **The tabs of the terminals say how each stands,** with a dot and a few words such as "runs 14 min" or "ended with 101". A double click gives a tab another name, and the middle button closes it. In the panel of Code a single terminal has no row of tabs, and the buttons to open, search and split stand in the head of the panel. When you have scrolled up, **Latest** goes back to where the shell is.
- **Terminal: Run Last Command at Every Save** types the last command again whenever a file of the project is saved, and **Terminal: Go to First Error of Last Command** opens the file at the line the compiler named. Both are in the palette.
- **The menus stay where they are in the Terminal workspace.** It had three of its own, and now it has those of the other workspaces. What needs a file is gray there and says so. Copy, Paste, Find and Select All are for the terminal.
- **What only Code can show brings Code to the front from the Terminal workspace:** a file, a page of the side bar, the problems. A path that you clicked in the terminal opened its file behind it, where nobody saw it. What Code had open before no longer takes its place a moment later.
- **Ask Agent About the Error** is in the Terminal menu, in the menu of a right click and in the palette, for the command that failed last. Where agents are switched off, the row says so.
- **A test that failed gets the same values again** when you run or debug it once more, if it has parameters. The debugger starts any test alone, in HIDL also one that plays in a scene, in Rust, Python, .NET, C++, JavaScript and Go.
- **More tests are found:** those of JavaScript and TypeScript with Vitest, Jest, Mocha or Node, and those of Go, Java, C++ and D.
- **A run of tests says how many passed,** such as "5 passed" or "1 failed, 4 passed", at the right end of its command. It is read from what `hidl test`, `cargo test`, nextest, pytest and Jest write.
- **Terminals in the same folder can be told apart.** The second one has a number behind the name of the folder, and one that runs something for a while is called after its command.
- **The rows of the terminal have more room,** and **Line Spacing** in the settings changes it. Frames and blocks that a program draws with characters still have no gaps.
- **The size of the terminal's text is the one in the settings.** It was a pixel smaller at first, and one step up made it smaller still.
- **What a program writes in the terminal can be read in every theme.** Colors that are too close to the ground, such as the gray that PowerShell gives to arguments in a light theme, are moved until they stand out.
- **Run Again runs all of a long command in PowerShell.** One that was longer than the terminal is wide was cut off at the edge, so another command ran than the one you had typed.
- **A language that writes with other letters doesn't move the caret.** Go to Definition, the next problem and a click in Problems went too far to the left in a line with letters such as ü, ß or 日 before the place, and its card was missing there.
- The Terminal workspace says in the status bar which shell is in front, its folder, the branch, its size and how many terminals there are. The terminals go to the edges of the window, and between two of them is only a thin line.
- **What you copy in the Terminal workspace is in the clipboard at once.** It got there only after you had gone back to another workspace.
- A tab of a file that you drag no longer follows the pointer after the window has lost the keyboard and the button was let go in another program.
- **The minimap of the terminal is off** until you switch it on in the settings. It took columns from the shell as soon as there were two screens of output.
- **The window of the Engine has a title bar like the first one,** with the menus at its left, the search in its middle and **Dock Back into Hex** beside the buttons of the window. The open scenes, Play and Publish have the row below it, as in the first window.
- **Hex asks before a game may use the network.** A game whose `project.hor` has `uses: [net]` waits for your answer if you haven't trusted its folder yet, however you start it, and the question is in the window where you pressed Play. Other games start at once, as they reach nothing outside of themselves. A game that Cargo builds is asked about there too. That was a card in the first window, where nobody saw it from the window of the Engine.
- **The side bar stays as wide as you made it.** In a window wider than 1280 pixels it was narrower after each start, and the panel below the code lower.
- **The panel below the code opens a little higher,** at three tenths of the window, so that a terminal in a small window has more than four rows. If you have dragged its edge before, it keeps your height.
- **The tabs of the panel say how things stand,** such as "Problems none", "Output done in 0.4 s" and "Tests 4 passed", also while the panel is closed.
- **The values behind a line are short while a program is debugged,** such as 0.0167, and those that have changed since the last stop are amber. The panel and the tooltip have all digits.
- **A file that another program or the Engine workspace writes is noticed in a few seconds also while a scene loads.** It could take 20 times as long as the loading held the window up.
- **Git Bash loses the first letter less often.** When the terminal had just got another size, because you moved its edge or the minimap came up, the next key was nearly always lost, and `true` ran as `rue`. It still happens now and then.
- **Ctrl+click goes to a definition also right after a click on the same word.** It used to choose the word when you were quick.
- **Hex no longer stands still while a language server or a shell starts.** On a busy computer Windows can take seconds for that. A shell or a task that can't be started says why in its terminal.
- **Shift+F5 no longer holds the window up.** A program that didn't answer its debugger kept Hex from doing anything for up to three seconds. It ends beside the window now, and what you start meanwhile begins as soon as it is gone.
- **Files open faster when their language server isn't installed.** Hex looked through every folder of the search path at each of them. It remembers that now, and looks again when you come back to its window.
- **A closed folder is gone everywhere.** The status bar went on naming its branch, and its scenes stayed among the open files of the Engine workspace. What isn't saved stays open.
- The commits in Source Control are without those that Git keeps for each stash. The stashes have a part of their own.
- When the window stood still for more than a second, the log says what it was doing.
- The activity bar says at Git how many files are changed.
- **Tooltips have a name, its keys and a line only where the name doesn't say it.** A button that can't be used now says why, in amber. The next tooltip comes at once as you go along a row of icons, and **View: Show Tooltip** (Ctrl+K Ctrl+I) shows the one of what has the keyboard.
- **A color is picked beside its value,** in the Inspector and in code, and what you look at stays in view. The card has the colors that the scene or the file already uses, and you can type the code, the opacity and how much brighter than white it is. Every change is seen at once and all of it is one step of undo. Esc brings the old color back, Enter or a press beside the card keeps the new one.
- **A kind of marker is made in a card beside the scene.** You can look around in the scene while it is open, and it stays when you go to the code and back. It says what is wrong with a name or a value while you type, and **Show the Script** has the component that is written. A value that markers in your scenes still give can't be taken out, and it says how many do.
- **What an extension asks carries its name.** A question has the name of the extension over it, and a list of one at its foot, so that nobody takes it for a question of Hex.
- **Configure Tasks** writes the tasks for the project that is in the folder at once. It asks only in a folder that has none or several, in the palette.
- A click on a change in Git always opens its diff. When Git was asked for something else at the same moment, nothing came and nothing was said.
- The Engine workspace reaches the edges of the window.
- **Settings count at once.** There is no Save and no Cancel any more. A change is in the file a moment after it was made, and the foot of the window says so, or why it can't be written. Whatever is put back to its default can be brought back with one click.
- **Settings for one project are a page of their own.** At the top of the window stand **For Me** and **For** with the name of the project. A setting that the project has its own value for says so, and the number behind each heading says how many differ from the default.
- **A preset is a row at the top of Looks.** It sets theme, density, fonts and motion in one step. When you have changed something, **Save as My Own** beside it keeps the look as it is. The height of rows is a setting too, comfortable or compact.
- **The parts of Hex are switched on and off in Hex, Modules.** Their programs, `hidl` and the player, come with Hex and lie beside it. Hex no longer installs or removes them by itself, so the four commands for that are gone. If one is missing, its row says so.
- **Every setting says in plain words what it changes, and every number has its unit.** The size of the interface is in percent, that of code in pixels and the time of a motion in milliseconds, where many used to be "1×" beside a slider. The switch for motion says Windows, On and Off, and On holds also where the system asks for less.
- **The font of the interface and the height of lines are settings again,** in Looks, Density and Size. Both font lists show everything that is installed, and for code the fonts with letters of the same width come first.
- **The search of the settings finds what is set elsewhere:** the keyboard shortcuts, the extensions and the settings as files, each with a button that leads there. The results stand in the order of the list at the left, and those whose name has the word come first.
- **Export Settings and Import Settings** take your settings and shortcuts to another computer in one file, from Hex, Files in the settings or from the palette. Importing shows first what would change, one line for each, and can be undone. Keys of services, sign-ins and folders of your computer are never in the file.
- **The font of the terminal does what it says.** The setting was there and changed nothing.
- **Mica stays.** The material was offered, but the next start had another one.
- The colors of Windows Aero have small cards with their names. They were large and empty.
- **Keyboard shortcuts are found by pressing them.** The list says for each command its keys, where they count, and whether they are from Hex, from the keys of Visual Studio, from an extension or your own. When you give a command keys that another one has in the same place, Hex asks first who gets them. Before, both had them and it was chance to which they went.
- 49 settings that did nothing are gone.
- **A hit in a Markdown file is shown in its text.** When the file was open as a page, the search used to go to the line behind it, where nobody saw it.
- **Everything is there from the first start:** files, search, Git, debugging and tests in the activity bar, the minimap, the row above the text and all tabs of the panel. Hex used to show each of them only when it was first of use. The command and the setting Show All Tools are gone with that. Whoever has switched off the minimap or the row above the text doesn't get it back.
- **Agents and Extensions are no longer in the activity bar.** Agentic is at the top of the window beside Terminal, and Extensions is in File, Preferences, with Ctrl+Shift+X as before.
- **The Explorer leaves out `.hex`,** where Hex keeps its cache and the settings of a project, as it does `.git`. **Show Hidden Files** in the menu of the tree, in the settings and in the palette shows both.
- The panels at the sides keep their width when the window gets another size, and also at the next start. The side bar is a little wider at first, but never takes more than about a quarter of the window.
- **Hair keeps its color in the sun.** Hair, brows and lashes made of flat strands with holes were taken for leaves, and the light that came through made them grey. Now a material with hair, lash, brow, beard or fur in its name lets none through. What the file itself or `translucency` of a `Material3D` says still counts first.
- **An image says the color under the pointer** and which pixel that is. From 400 % on the pixels of a large image have hard edges too, where they were blurred under the lines of the grid. A double click shows the place that was clicked at its real size, and no longer the middle. The image can't be moved out of sight any more, and the arrow keys for up and down go the way they say.
- **The light of an HDR image is changed with the mouse too.** The exposure, the tone map, false colors, zebras and the split are buttons in the toolbar over the image. The tone maps are those of the engine, with AgX among them, so a sky looks as it does in a scene, and the split stays upright when the image is turned.
- **What belongs to a project is one page of the settings.** **File, Project Settings** leads to **For** your project, in place of the windows HIDL Project Configuration and Script Execution Settings. Its name, its version, its packages and how its scripts run are there, a change is written into `project.hor` at once, and what makes no sense is refused with the reason. A game, a program and a library each have only the rows that do something for them, and the two commands lead there under their old names too.
- **Publish makes HIDL programs too,** not only games, and takes the place of the HIDL Build Center. **Run, Publish** checks the scripts, runs the tests and makes one file that needs neither Hex nor HIDL. It says before that which files the scripts name that aren't in that file, and **Run It** starts the program afterwards in a terminal. The program goes into the folder `dist` and no longer beside `project.hor`, and its SHA-256 is the last line of what the tools say. The palette finds Publish by the old names, and your keys for them still work.
- HIDL Project Configuration had switches for capabilities and fields for the window, the theme, the icon, assets and translations that nothing outside of that window ever read. They are gone, and new projects no longer have these fields. What a program may do outside of itself is decided by `uses`, and the page has it under **What Scripts May Do**. If your `project.hor` has `capabilities`, `window`, `theme`, `icon`, `assets` or `locales`, you can delete them.
- **Files and folders may have any name.** Hex ended when a folder had a file such as `Café.md` or `日本語.md` in it. If one came into the folder that was open last, Hex ended at every start.
- **A start that fails keeps nobody out.** If Hex ended before its window was there for ten seconds, the next start leaves out the folder and the files that were open, says so, and has a button that opens them. Unsaved text comes back all the same.
- The profile folder is private to its user.
- **Save** works for a text without a file when its tab or Hex closes. Hex asks for the file, saves the text there and closes the tab. Cancel leaves it open.

### Known faults

- In Git Bash the first key after the terminal got another size can still be lost, at the prompt and in a program such as vim. It happens in a console of Windows without Hex too. In our tests PowerShell and the Command Prompt never lost one.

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
- Hex switches off most programs that a repository's own settings can start, but this isn't complete yet. Folders from strangers that have a `.git` inside shouldn't be opened yet.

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
- Hex asks once for each folder whether it is trusted, before language servers, tests, notebooks, agents, games or tasks start from it. It switches off most programs that a repository's own settings can start. This isn't complete yet, so don't open folders from strangers that have a `.git` inside.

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
