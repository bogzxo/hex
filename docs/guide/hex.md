# Finding your way around Hex

Everything Hex can do has a name. **Ctrl+Shift+P** opens the list of all of it: type a part of the name and press Enter. The same list finds files, names in the code, settings and text. The list also shows the key of a command, and `Preferences: Open Settings` (**Ctrl+,**) is where keys and everything else can be changed.

On a Mac, Cmd takes the place of Ctrl.

## The start screen

While no file is open, Hex shows what you worked on last. The large card is your last project, with its scene or the lines you were at, and **Enter** or a click goes on there. The arrow keys go to the others. **Remove from Recent** in the menu of a card, or **Delete**, takes one away, together with the small image and the few words that Hex keeps of it in its own folder. The project itself stays as it is.

With nothing opened yet, the cards are things to begin with. The first of them opens a small game in which you change one number and watch the hero jump higher.

At the left are new files and projects, opening and cloning, and below them the first steps, one at a time. A right click on the step hides them.

## Four workspaces

The switch is at the top of the window.

| Workspace | What it is for |
|---|---|
| **Code** | Code and layouts |
| **Engine** | Scenes and prefabs, and playing the game |
| **Agentic** | Work with agents |
| **Terminal** | Terminals over the whole window |

All of them show the same project, so a script you save in Code is in the game you play in Engine. If there is an error in it, the game goes on with the old scripts and says so, and Problems has the line. A scene opened in Code is shown as text. **Preview** at the right end of the tabs shows the scene beside it, 2D or 3D. It is off at first and stays as you leave it in each project.

## Go somewhere

| Key | Where to |
|---|---|
| Ctrl+Shift+P | Anything: commands, names in the code, files, settings, and the text of all files |
| Ctrl+P | The same with files first |
| Ctrl+T | Anything with a name, files and symbols in one list |
| Ctrl+G | A line |
| Ctrl+Shift+. | A symbol in this file |
| F12 | Where the name under the cursor comes from. On the definition itself it lists where the name is used |
| Ctrl+click | The same for the name you click. An address opens in the browser, and in Markdown a link leads to its file or its heading |
| Shift+F12 | Everywhere it is used |
| F7 and Shift+F7 | The next and the previous place in this file where it is used. In HIDL F7 is the execution heatmap, in Markdown the preview and in a CSV file the table |
| Alt+Left and Alt+Right | Back to where the cursor was before, and on again |
| Ctrl+K Ctrl+Q | Where you wrote last, and once more for the place before that |
| Ctrl+Alt+Left and Ctrl+Alt+Right | The next part of a name such as `oneTwo` or `one_two` |
| Ctrl+Tab | The tab you used last |
| Ctrl+Shift+E | The tree of files |
| F6 | The next part of the window, which are the text, the panel and the side bar |
| Ctrl+1 | Back to the text |

A sign in front narrows the list: `>` to commands, `@` to the names in this file, `#` to the names of the project, `:` to a line, and `?` says what the signs do. `= 6 * 7` is worked out, and Enter copies the answer. **Ctrl+Enter** opens a file beside the one in use, and **Ctrl+Up** and **Ctrl+Down** go from one group to the next.

`File: Open Recent...` lists the folders and files you had open lately. **Ctrl+K F** closes the folder with its files, and files that aren't saved stay open.

`Git: Clone Repository...` copies a Git repository into a new folder. It asks for the address, or only for `owner/name` if the repository is on GitHub, and then for the folder that the new one goes into. You can go on working meanwhile. The status bar says how far it is, and a card offers to open the copy when it is there.

## Several windows

**Ctrl+Shift+N** opens another window, which starts empty, and `File: Open Folder in New Window...` one with a folder. The next time you start Hex, it opens what the first window had. If you close that one before the other, it is what the other had.

**Ctrl+F11** takes the Engine workspace out into a window of its own, so that the code is on one display and the scene or the game on the other. The button beside **Engine** at the top does the same, and so does dragging **Engine** out of the window. A right click on it chooses the display. It is still one Hex. A script that you save in the first window is in the game in the second, a click on a script or an error opens it beside the code, and where a breakpoint stops the game, the code window shows the line while the game stays in view.

Ctrl+F11 again, the button **Dock Back into Hex** or closing the window puts the workspace back into the first window, with everything that isn't saved yet. The project remembers that it was out, and where.

**F11** fills the whole screen with the window and leaves it again. While something is debugged F11 is Step Into, and **Shift+Alt+Enter** does it.

## Find and replace

**Ctrl+F** finds in the open file, **Ctrl+H** replaces there. With Shift, **Ctrl+Shift+F** and **Ctrl+Shift+H**, the same goes for the whole project. The button with the three dots opens the boxes for the files to include and to exclude, and **Alt+O** searches only the files that are open. **Up** and **Down** in the box bring back earlier searches, and **F3** goes to the next match in whichever file is open. **F4** goes through the results in all files and **Shift+F4** back, also while the keyboard is in the code. **Alt+Enter** selects all matches at once, each with a caret of its own. With regular expressions on, `\n` is the end of a line, so that a search can go over several lines and a replacement can write them. Several lines that are pasted into the box become such an expression. In a replacement `$1` is what the first pair of brackets found, `\u$1` begins it with a capital and `\U$1` writes all of it in capitals, and `\l` and `\L` do the same with small letters. Files over 4 MB are left out. Below the hits it says how many those are, and **Search them too** looks into them as well.

## Write

| Key | What it does |
|---|---|
| Ctrl+Space | Suggests what can be written here |
| Ctrl+. | Offers repairs for what is underlined |
| F2 | Renames a symbol everywhere |
| Shift+Alt+F | Formats the file |
| Shift+Alt+O | Puts the imports in order and removes unused ones |
| Alt+Up, Alt+Down | Moves the line |
| Ctrl+Alt+Up, Ctrl+Alt+Down | Adds a cursor above or below |
| Shift+Alt and a drag | Selects the same columns of every line |
| Ctrl+Shift+Alt and the arrow keys | The same without the mouse |
| Ctrl+Shift+[ and Ctrl+Shift+] | Folds and unfolds |
| Ctrl+K Ctrl+0 and Ctrl+K Ctrl+J | Folds and unfolds everything |
| Ctrl+K Ctrl+- and Ctrl+K Ctrl+= | Folds and unfolds everything except where the caret is |
| Ctrl+K Ctrl+8 and Ctrl+K Ctrl+9 | Folds and unfolds what is between `#region` and `#endregion` |
| Ctrl+K Ctrl+, | Folds the selected lines |
| Ctrl+\ | Two files side by side |
| Ctrl+K Ctrl+\ | Two files, one above the other |

`Snippets: Surround with Snippet...` puts something around the lines that are selected, such as an `if` or a loop. Snippets have the form of VS Code, and `Snippets: Configure Snippets for This Language` opens the file for your own. One with `$TM_SELECTED_TEXT` in it can be put around something too. With several cursors a snippet or a suggestion is written at each of them.

`Edit: Toggle Column Selection Mode` makes every drag select columns. While it is on, the status bar says so, and a click there switches it off.

In HTML, XML and JSX the closing tag gets its new name while you write in the opening one, and the other way round. **Linked Editing** in the settings turns that off.

In Markdown Enter begins the next item of a list, and in an empty item it ends the list. A web address that you paste over selected words becomes their link. In code Enter goes on with a documentation comment such as `///` or `/**`. **Shift+Enter** starts a plain line. **Continue Lists and Comments** in the settings turns it off.

Code that was copied from a page or a chat often has characters in it that can't be seen, or quotes and letters that only look right. Hex marks them. Rest the pointer on one to read what it is and to replace it. **Replace Ambiguous and Invisible Characters** in the command palette does that for the selection, or for the whole file when nothing is selected. **Unicode Highlight** in the settings turns the marks off.

A rename also changes files that aren't open. They get a tab and aren't saved until you save them. The message about it says how many there are, and **Undo** there takes the whole rename back. The same happens when you give a file another name in the file tree, or move it, and other files import it.

What is wrong is underlined, and **Ctrl+Shift+M** lists all of it. A click on a line in the list goes there.

## Look through files

A click in the file tree, on a search result or on a change in Source Control opens the file in a tab with its title in italics. The next click shows its file in the same tab. The tab stays when you write in it, double-click it or the row, drag it, pin it, or press **Ctrl+K Enter**. **Preview Tabs** in the settings turns this off, so that each file gets its own tab.

A Markdown file has **Text**, **Both** and **Preview** at the right end of the tabs, a CSV or TSV file **Text** and **Table**, and a layout **Code**, **Both** and **Design**. **F7** goes from one to the next. In the table you edit values in rows and columns, and saving writes the same file.

The design of a layout has its parts in the Hierarchy at the left and their values in the Inspector at the right. What you change there or on the canvas is written into the code, and what you write in the code is on the canvas at once. In a narrow window the Hierarchy and the Inspector open over the canvas, with the two buttons at the ends of its bar.

The button beside the title of the search opens all results as one text. Each piece has the name of its file over it, and a click on the name opens the file. What you change there is written to all the files when you save.

## Two editors side by side

**Ctrl+\\** splits the editor, and the same again makes it one. Each half has its own tabs, with the path of its file above the text.

Drag a tab into the other half to move it there, or to the edge of the text to split the editor at that side. **Ctrl+K Shift+Right** and **Ctrl+K Shift+Left** move the tab without the mouse, and **Ctrl+K Ctrl+Right** and **Ctrl+K Ctrl+Left** go to the other half. A file can be open in both. It stays one text, so what you write in one half is in the other at once, and closing its tab in one half leaves the other as it is.

**Ctrl+Enter** opens a file beside the one in use, in the file tree, in Go to File (**Ctrl+P**) and on a search result. **Ctrl+K F12**, or a click with **Ctrl** and **Alt**, does the same with the definition of a name.

## Commit what changed

**Ctrl+Shift+G** opens Source Control. It is one list, which goes with the arrow keys too. At its top is the branch with what it is ahead or behind, then the message and **Commit**, then what is staged, what is changed, the stashes and the commits. A heading says how much is in its part while it is folded.

A line has its buttons at the end while the pointer is on it or while it is chosen. **+** stages a file and **−** takes it out again. The arrow puts a file back as it was, which Hex asks about in the same place, since there is no way back from it. Files that are new are left alone when all changes are discarded. With nothing staged, Hex asks whether **Commit** is to take everything. The arrow beside the button offers more, such as changing the last commit. **Ctrl+F** looks for a file or a commit.

## Compare what changed

A click on a file in Source Control compares it with what Git has. What is the same on both sides is level, and the words that changed stand out in their lines. Each side says above it what it is, such as the last commit or your file.

The change that is looked at has its buttons, **Stage** and **Revert**, or **Unstage** in a file that is staged. A right click on a change offers the same. **Alt+F5** goes to the next change and **Shift+Alt+F5** back, and **Alt+F6** goes to the other side.

At the right end of the tabs are the number of the change, the arrows, and **Side by Side** or **Unified**, which shows both versions as one text. In scenes, prefabs and layouts **Values** lists what changed by its name. The three dots hide or show the lines that are the same and leave out whitespace at the ends of lines. Hex remembers that for all comparisons. A click on a row with "lines are the same" opens it.

The right side of a file that isn't staged can be written in, and **Ctrl+S** saves it. `Git: Open File from Diff` leads from there to the file itself.

`File: Compare Active File With...` compares two files that have nothing to do with Git.

The change of an image is shown as two images. They stand beside each other, or the new one covers the old one up to a line that you can drag. **Difference** marks the pixels that aren't the same and says how many they are. Both are zoomed and moved together. When a program saves the image again, the comparison shows the new version. Two images that are selected in the file tree are compared the same way.

Source Control lists the newest 350 commits. A search for a word in a title looks through those, and a line at the end of the list goes on with older ones. A hash finds its commit however old it is. A click on a commit shows what it changed in a tab that has its hash and its title, and the next commit takes the same tab until you pin it.

**Copy Permalink to Line** in the Git menu copies the address that the selected lines have on GitHub or wherever else the project is, to show them to somebody. The address belongs to the commit you have, so it still shows the same lines when the file has changed.

## Put two versions together

When a merge stops, Source Control says so at its top and lists the files that need you. A click on one opens it in a tab of its own. Your version and the other one stand above, in blue and in purple, and the result stands below. You can type in the result, as in any file.

What only one side changed is in the result already. That goes for single values too. If one side gave a door another width and the other side another color, the line has both. A note behind such a line says where it comes from.

What both sides changed is a conflict, and your own line stands there until you decide. A card at the line shows what each side made of it. **Take** one side, take **Both**, or write the line yourself. **Alt+1** and **Alt+2** take your side and the other one, **Alt+3** and **Alt+4** take both in one order or the other, and Escape puts the card away. **Alt+F5** goes to the next conflict and **Shift+Alt+F5** back. **Show Base** shows what both sides began with. The three dots take one side for everything that is still open, or start over.

**Complete Merge** or **Ctrl+S** saves the result and stages it. With the tab closed, Hex keeps what you decided until you open the file again. When no conflict is left, **Commit Merge** in Source Control finishes the merge, and **Abort** goes back to where you were before it.

## Run and look inside

| Key | What it does |
|---|---|
| F5 | Starts the game or the program, and goes on after a stop |
| Ctrl+F5 | Starts it without the debugger, so nothing stops it |
| Shift+F5 | Ends it |
| F9 | Sets or takes away a breakpoint, like a click beside the line number |
| F10 | One line further |
| F11 | Into the function that is called |

While the program stands still, the values are beside the lines of the code. **Ctrl+Shift+Y** opens the Debug Console in the panel at the bottom. An expression that you type there is worked out with the values of the function where the program stopped.

**Ctrl+`** opens a terminal in the project's folder. **Run Selected Text** in the Terminal menu runs the lines that are selected in the code there, or the line with the caret when nothing is selected. A right click opens a menu to copy, paste, search and split. **Line Spacing** in the settings of the terminal says how far its rows are apart.

The button with the four corners at the right end of the panel gives it the place of the editor too. The text comes back as soon as you go to it or open a file.

PowerShell, Git Bash and the Command Prompt tell Hex where each command begins, how it ended and which folder they are in. So the line that you type is coloured and its words are completed, and each command is a block with a line at its left: green when it passed, blue while it runs, red when it failed. At its right stand when it began, how long it took and what it ended with. After a run of tests it says how many passed. With the pointer over it you can copy its output, run it again or fold it, and with agents switched on **Ask Agent** gives them a command that failed. The palette has **Terminal: Go to Previous Command**, **Terminal: Copy Output of Last Command**, **Terminal: Go to First Error of Last Command** and **Terminal: Run Last Command at Every Save**. Nothing in the files of your shell is changed for it. Zsh, Fish and the shells of WSL start as they are, and so does every other one once **Shell integration** is off in the settings.

When Hex wants to know something, such as whether it may run the code of a folder, it asks in the lower right corner. The question stays until you answer or close it. **Ctrl+Shift+A** gives it the keyboard, where the arrow keys go through the answers. Everything it has said is behind the bell at the lower right.

**Ctrl+Shift+M** opens Problems, which lists by file what language servers and the last build found. A click or **Enter** goes to the place. Where nothing has checked the open file, a line says so with the reason, and **Set Up** installs what is missing. A press on **Errors**, **Warnings** or **Notes** above the list hides them or shows them again. Where Hex knows a problem, its line says it in plain words and has two icons at its end, one for the repair and one for the words of the compiler.

## Try the rules of a game

**Test Explorer** (Ctrl+E T) lists every test, `test "the gate opens" { … }`, by its sentence. One with `@scene(scenes.Level)` in front of it plays in that scene, without a window, and has the scene behind its name. **Ctrl+R A** runs all tests, **Ctrl+R T** the one with the caret in it. Below a test that failed stands why, and a click on the place opens the line. With the keyboard, Right goes to that place and to the buttons beside it, and Escape goes back to the list.

A test with parameters runs for many values. If it fails, what it says has the simplest ones that do, and when you run it again it gets the same ones until it passes.

**Debug Failed Test** in the command palette runs a test again, with the values that it failed with, and stops where it went wrong. From there you can step back.

## Let an agent work for you

**Ctrl+Alt+A** opens the Agentic workspace. An agent there is Claude Code, Codex or Antigravity, as you have installed it and signed in, or a model on your computer. Say what you want, and after `@` name the file, function or entity that you mean. It works with the tools of Hex: it changes code and scenes, runs tests, plays your game, stops it at a line and goes back in time in it.

Below the message you choose what it may do by itself. **Asks before commands** lets it change files and asks before it runs something, **Only plans** changes nothing. A question stands at the end of its chat and on a card in the lower right corner.

**Changes** at the right shows what it changed, line by line. Take back one piece, one file or a whole turn. What you wrote yourself in the meantime stays. An agent can start others for parts of its work, which stand below its chat. **Ctrl+Alt+.** goes to the next chat that needs you.

What you write and what the agent reads goes to the maker of its program, only the model on your computer keeps it here. In a folder that you don't trust no such program starts. `docs/agents.md` in the repository of Hex says exactly what is passed on.

## Several things in a scene

A click with Ctrl adds something to what is chosen, or takes it out again. A frame drawn from an empty spot of a 2D scene chooses all that it touches, and in 3D you hold Shift for that. In the tree Shift takes everything up to the one you click, and Ctrl+A everything beside it.

What is chosen moves, turns and is deleted together. The Inspector then changes all of it at once and shows a dash where the values differ.

## Your text is safe

Hex keeps a copy of what isn't saved yet, about a second after you typed it. That goes for scenes and prefabs too. After a crash or a power cut it is all back when Hex starts, and one undo shows the file as it was on the disk.

**Auto Save** in the settings saves a file a moment after you stop writing. **Auto Save on Focus Change** saves it when you go to another tab, another part of the window or another program. With either of them, closing a file saves it without a question. A file that another program changed meanwhile is never written over.

When another program changes a file that is open, Hex shows the new text. If you had changed it as well, in other lines, you get both changes, and yours isn't saved yet. For the same lines Hex asks and overwrites nothing by itself. When a file is deleted, its tab stays and says so, and **Ctrl+S** writes the file again.

A file from before Unicode, such as one with umlauts from an old Windows, is saved in the encoding that it had. The status bar says which one that is. If it's the wrong one, a click there and `Reopen with Encoding...` reads the file again, and `Save with Encoding...` changes it for good.

## Settings and keys

**Ctrl+,** opens the settings. A change counts at once and is in the file a moment later, so there is nothing to save. Type a word at the top to find a setting, also by what it is called in other editors. The point before a name says that the setting isn't at its default, and the arrow behind the name puts it back.

**For Me** holds everywhere. **For** with the name of the open project holds only there, and is kept in the folder `.hex` of the project, so everybody who works on it has the same. `Open as a File` shows the settings as text.

**Ctrl+K Ctrl+S** opens the keyboard shortcuts. Type a part of a name, or press keys to see what is on them. Enter gives the chosen command new keys, Delete takes them away and Backspace puts the default back. The same keys can do different things in different places, such as in the code and in the Engine workspace. If they mean two things in one place, the list says so, and Hex asks before it takes them from another command.

Whoever comes from Visual Studio finds its keys in the settings under **Keys**. Your own keys stay as they are when you switch.

## Next

**Your First 3D Game** in the Help menu goes from an empty folder to a game you can give to somebody. **Writing an Extension** beside it shows how you give Hex a command of your own. **New Project** makes one that works, under HIDL, and F5 starts it in the Hex you are in.
