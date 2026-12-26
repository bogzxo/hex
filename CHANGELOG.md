# Change log

What is new in Hex, and what somebody who works with it has to know when they take a new version.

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
