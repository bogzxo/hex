# Agents: what Hex starts and what they get

This page says which programs Hex starts for the Agentic workspace, what they learn about your project, and who receives it.

## The programs

| Agent | Program | Who gets what it reads |
|---|---|---|
| Claude Code | `claude` | Anthropic |
| Codex | `codex` | OpenAI |
| Antigravity | `agy` | Google |
| Local | `llama-server` of llama.cpp | Nobody. The model runs on this computer |

The first three are the programs that you installed yourself, from the pages of their makers ([Claude Code](https://code.claude.com/docs/en/setup), [Codex](https://learn.chatgpt.com/docs/codex/cli), [Antigravity](https://antigravity.google/docs/install/?tab=cli)). Hex installs none of them and changes nothing in them. If one is missing, Hex says so and offers the page. You install it yourself and agree to its maker's terms while doing so.

They work with your own sign-in and your own plan or key. What you agreed on with the maker holds here too. **Hex has no sign-in for them, never asks for a password or a key of theirs, and doesn't read the files in which they keep them.** If nobody is signed in, Hex says so and offers to open the program in the terminal. It opens as it is, without a word from Hex, so its first questions and its terms are yours to read and answer. No session begins before that. To find out, Hex runs `claude auth status` and only looks at whether it succeeds. Codex and Antigravity say it themselves when Hex starts them.

Hex starts an agent's program as soon as you begin to write a message to it, in the folder of your project: `claude` with lines of JSON in and out, `codex app-server` or `agy acp`. That way it has connected to its servers when you send the message, and hears it at once. Hex also tells Claude Code (`CLAUDE_CODE_MCP_STARTUP_WAIT_MS`) not to hold back your message until the last of your own servers answers, unless you have set that yourself. **What you write goes to the program only when you send it.** The program stays with the chat, so it hears what you say while it works. After ten minutes without work it ends, when four others rest beside it already the one that rested longest ends sooner, and with the chat or with Hex it ends at once, even if Hex itself is ended by force. What it has started ends with it. The next message carries its session on.

The local model has no program of a maker, so Hex itself asks it, runs the tools that it calls and tells it what they answered, for at most sixty rounds in a turn. It gets the same tools under the same rules, as many as its room allows, and what the project says in `AGENTS.md` or `CLAUDE.md` if you trust the folder. For that Hex starts `llama-server` on this computer, where only programs of this computer reach it, unless one answers there already.

When Hex looks for the programs, it only asks each for its version. **In a folder that you don't trust, none of the three starts, and Hex asks you first.** That matters, because `claude` leaves out its own question about trusting a folder when another program starts it.

## What Hex passes on

- **Your message**, with the names of files, declarations and entities that you put into it after `@`. That passes on the name and the place, and the agent reads the rest itself. Where an agent can't go on with an earlier conversation, such as in a copied chat, the words from before go along, at most 60,000 characters of them.
- **How Hex's tools are meant, and an overview of the project**, once at the beginning of a session: the names of its files with how many lines each has, or how many files of each kind lie in a folder if there are many. Files that Git ignores aren't in it.
- **The mode, the model and the effort** that you chose for the chat.
- **The answers of Hex's tools**, and only when the agent calls one. Depending on the tool that is text of your files as it stands in the editor, saved or not, errors and types, what Git knows, the results of tests and builds, values in the debugger, the content of a scene, and from a game its log, its values, what was pressed and screenshots.

The agent's program passes all of that on to its maker, because the model runs there. Beside that it reads files of your project by itself and runs commands, as it does in a terminal. What it then sends is up to the program and its settings, not to Hex.

Hex itself sends your chats nowhere else.

**AI Edit** (Ctrl+I) and the predictions while you type are something else. They ask the model that the settings name, which is on this computer unless you give the address of another one, and send it the text around the cursor.

## What an agent may do

| Mode of the chat | Reads and looks | Changes files and scenes | Runs tests, builds and games |
|---|---|---|---|
| **Only plans** | yes | no | no |
| **Asks first** | yes | asks you | asks you |
| **Asks before commands** | yes | yes | asks you |
| **Asks a second model** | yes | yes | yes |
| **Asks nothing** | yes | yes | yes |

This table is about the tools of Hex. The agent's program has tools of its own, and Hex tells it the mode of the chat for those. What the program wants to ask you then stands at the end of the chat, for example before it runs a command, and on a card as long as that chat isn't in front. The agent waits for your answer. **No** is always the last one, and the Enter key gives it. **Allow in This Chat** holds for that same command, for the tools of Hex that run something, or for all files of the project except those in hidden folders such as `.git`, until you close or clear the chat, or close Hex. Hex writes none of it into the settings of the program.

**Asks a second model** is there for Claude Code and Codex, whose makers offer it. Before the program runs a command of its own, it asks a second model of its maker whether the command does harm. That model gets what the maker passes on to it, and Hex doesn't take part. What the second model leaves open still comes to you, and so does an expression that the agent wants to evaluate in the debugger. It can be wrong, so choose this only in a project that you can get back. In the other modes only you are asked, because Hex tells Codex so.

Hex says yes for you to a command that only reads files of the project, such as `ls`, `rg left scripts | head`, `Get-Content project.hor` or a loop that does nothing else, if you trust the folder. It asks as soon as a command names a place outside of the project, a variable or a program that Hex doesn't know as one that only reads.

**Always Run hidl test Here** holds for every command that begins with these two words, in every chat of this project folder, until you take it back with **Agents: Ask Again Before Commands in This Project**. It is only offered in a trusted folder and for one plain command. Hex asks each time when a command consists of several, writes into a file, hands a script to Python, Node or a shell, uses a program such as `rm`, `mv` or `curl`, or pushes or resets with Git. A chat that **only plans** still runs nothing but commands that only read.

In the mode **Asks nothing** Hex says yes to everything for you, and Codex works without its sandbox. Choose that only where nothing can be lost.

Changing files includes making new ones and deleting them.

An agent plays a game of its own, without a window. What it presses goes only into that game, never to the mouse or the keyboard of the computer. As long as it has none, it may look into the one that you play, and pause it.

## Taking changes back

Undo in a chat takes back what the agent did in its last turn, and **Reject** what is in the list of changes. That covers the changes that the agent made with the tools of Hex or of its own program, and also those that a command made, such as a formatter that ran over your files. For that Hex reads what is in the project before the agent gets your message, and compares it afterwards. What you wrote yourself in the meantime stays, and if both of you changed the same lines, Hex undoes nothing and says which file it is. The other files of the turn can then be undone one by one.

There are limits to it.

- A file that Git ignores and that only a command changed isn't covered, nor is anything outside of the project.
- A file over 4 MB that a command changed or deleted can't be restored. It stays as it is, and Hex says so when you undo the turn.
- Your message waits ten seconds at most until the project has been read. If that takes longer, a change that a command makes at the very beginning may not be covered.
- What another program saves during a turn, such as a second editor, counts as the agent's. What you type or save in Hex doesn't.
- If two chats run commands at the same moment, Hex can't tell which of them changed a file.
- What a command did beyond files, such as a commit, a package that it published or a program that it started, stays as it is.

## When a game stops

When a script fails or the game's program ends by itself while you play from Hex, Hex asks on a card whether an agent shall look for the reason and repair it.

- **Repair It** starts a new chat that **asks before commands**, with the agent that you chose last. Its first message is what Hex knows about the crash, with the line that failed, the values in it and what was pressed before. The maker of the agent's program receives that, like everything else in a chat.
- **Always in This Project** does the same from now on without asking. The command `Agents: Repair Games of This Project by Itself or Ask First` switches between the two. Hex still asks when you have breakpoints in your scripts, because then you are looking for something yourself.
- **Not Now** leaves this project alone until you close Hex.

In this chat the agent may play the game and run its tests without asking, because you allowed that with the repair. Hex then looks for itself whether the repair holds. It plays the same inputs again, and a new test has to fail without the repair and pass with it. An agent has three tries and 150,000 tokens, not counting what it reads again from its maker's cache. Then Hex stops it and says how far it came. **Reject All** in the chat takes back every change that it made to files.

Nothing of this happens in a folder that you don't trust. While another chat works, the repair waits, and it stops if another chat changes a file that it has changed too. Which projects are repaired without asking is kept in Hex's own data folder, not in the project, so no project can switch it on for you.

## Programs that you start yourself

An agent in a terminal can use the tools of Hex too, while Hex has the same folder open. `Agents: Show How to Connect Claude Code (MCP)` shows the line that sets it up. Such a program may only read and look, and only programs of your own user account reach Hex. The setting **MCP Server** switches it off.

## What stays on this computer

- The chats, and what files held before an agent changed them, so that you can undo it. A chat is also saved while its agent works, so little is lost if the computer switches off. What is kept for undoing takes about 50 MB for each chat, and the last turn is kept even if it is larger.
- While you play a game from Hex, what you press in it, in `.hex/cache/last_run` of the project. Text in a field that hides it isn't written. The next run replaces the file. If the game's program ends by itself, it can be played again with that. It leaves the computer only when an agent asks about that crash.
- The screenshots that a tool of Hex gave to an agent, so that the chat can still show them. All chats together keep at most 200 MB of them.
- The screenshots that Hex makes for you after an agent has changed a scene, above **Changes**. For that it starts the game without a window and holds it at its first tick, only in a folder that you trust. **Follow the agent** switches that off for a project. The agent doesn't get them, and they count towards the same 200 MB.
- The names of the models that a program offered when it was started last, for the menu of a chat.

## No agents

`--no-ai` starts Hex without any of this. For good, switch off the module **Agentic Workspace** in the settings.
