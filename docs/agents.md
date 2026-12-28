# Agents: what Hex starts and what they get

This page says which programs Hex starts for the Agentic workspace, what they learn about your project, and who receives it.

## The programs

| Agent | Program | Who gets what it reads |
|---|---|---|
| Claude Code | `claude` | Anthropic |
| Codex | `codex` | OpenAI |
| Antigravity | `agy` | Google |
| Local | `llama-server` of llama.cpp | Nobody. The model runs on this machine |

The first three are the programs that you installed yourself, from the pages of their makers ([Claude Code](https://code.claude.com/docs/en/setup), [Codex](https://learn.chatgpt.com/docs/codex/cli), [Antigravity](https://antigravity.google/docs/install/?tab=cli)). Hex installs none of them and changes nothing in them. If one is missing, Hex says so and offers the page. You install it yourself and agree to its maker's terms while doing so.

They work with your own sign-in and your own plan or key. What you agreed on with the maker holds here too. **Hex has no sign-in for them, never asks for a password or a key of theirs, and doesn't read the files in which they keep them.** If nobody is signed in, Hex says so and offers to open the program in the terminal. It opens as it is, without a word from Hex, so its first questions and its terms are yours to read and answer. No session begins before that. To find out, Hex runs `claude auth status` and only looks at whether it succeeds. Codex and Antigravity say it themselves when Hex starts them.

Hex starts an agent's program as soon as you begin to write a message to it, in the folder of your project: `claude` with lines of JSON in and out, `codex app-server` or `agy acp`. That way it has connected to its servers when you send the message, and hears it at once. Hex also tells Claude Code (`CLAUDE_CODE_MCP_STARTUP_WAIT_MS`) not to hold back your message until the last of your own servers answers, unless you have set that yourself. **What you write goes to the program only when you send it.** The program stays with the chat, so it hears what you say while it works. After ten minutes without work it ends, when four others rest beside it already the one that rested longest ends sooner, and with the chat or with Hex it ends at once, even if Hex itself is ended by force. What it has started ends with it. The next message carries its session on.

The local model has no program of a maker, so Hex itself asks it, runs the tools that it calls and tells it what they answered, for at most sixty rounds in a turn. It gets the same tools under the same rules, as many as its room allows, and what the project says in `AGENTS.md` or `CLAUDE.md` if you trust the folder. For that Hex starts `llama-server` on this computer, where only programs of this computer reach it, unless one answers there already.

When Hex looks for the programs, it only asks each for its version. **In a folder that you don't trust, none of the three starts, and Hex asks you first.** That matters, because `claude` leaves out its own question about trusting a folder when another program starts it.

## What Hex passes on

- **Your message**, with the names of files, declarations and entities that you put into it after `@`. That passes on the name and the place, and the agent reads the rest itself. Where an agent can't go on with an earlier conversation, such as in a copied chat, the words from before go along, at most 60,000 characters of them.
- **How Hex's tools are meant, and an overview of the project**, once at the beginning of a session: the names of its files with how many lines each has, or how many files of each kind lie in a folder if there are many. Files that Git ignores aren't in it.
- **The names of Hex's skills** with a sentence on when to read each, at the same time. They are texts on how to write HIDL and make games with Horizon, in the folder `skills` beside Hex. The agent reads them with the tool `docs`, and nothing is written into your project. For agents that you use without Hex, **Agents: Add Agent Skills to Project** copies them into `.agents/skills` and `.claude/skills` of the project, and asks before it replaces other versions.
- **The mode, the model and the effort** that you chose for the chat.
- **The answers of Hex's tools**, and only when the agent calls one. Depending on the tool that is text of your files as it stands in the editor, saved or not, errors and types, what Git knows, the results of tests and builds, values in the debugger, the content of a scene, and from a game its log, its values, what was pressed and screenshots.

The agent's program passes all of that on to its maker, because the model runs there. Beside that it reads files of your project by itself and runs commands, as it does in a terminal. What it then sends is up to the program and its settings, not to Hex.

Hex itself sends your chats nowhere else.

**AI Edit** (Ctrl+I) and the predictions while you type are something else. They ask the model that the settings name, which is on this computer unless you give the address of another one, and send it the text around the cursor.

## What an agent may do

| Mode of the chat | Reads and looks | Changes files and scenes | Runs tests, builds and games |
|---|---|---|---|
| **Plan Only** | yes | no | no |
| **Ask First** | yes | asks you | asks you |
| **Ask Before Commands** | yes | yes | asks you |
| **Approval by Model** | yes | yes | yes |
| **Never Ask** | yes | yes | yes |

This table is about the tools of Hex. The agent's program has tools of its own, and Hex tells it the mode of the chat for those. What the program wants to ask you then stands at the end of the chat, for example before it runs a command, and on a card as long as that chat isn't in front. The agent waits for your answer. **No** is always the last one, and the Enter key gives it. Each button names what it allows. **Allow All Changes in This Chat** holds for all files of the project except those in hidden folders such as `.git`, and **Allow the Tests in This Chat**, **Allow the Game in This Chat** and their like for the tools of Hex that run these. They hold for the chat and its agents until you close or clear the chat, or close Hex. If one of the agents asks, the button says **for This Agent** and holds only for that one. Hex writes none of it into the settings of the program.

**Approval by Model** is available for Claude Code and Codex, whose makers offer it. Before the program runs a command of its own, it asks a second model of its maker whether the command does harm. That model decides in your place, and it can be wrong, so choose this only in a project that you can get back. No chat begins with it, you choose it each time. The model gets what the maker passes on to it, and Hex doesn't take part. What it leaves open still comes to you, and so does an expression that the agent wants to evaluate in the debugger. In the other modes only you are asked, because Hex tells Codex so.

Hex says yes for you to a command that only reads files of the project, such as `ls`, `rg left scripts | head`, `Get-Content project.hor` or a loop that does nothing else, if you trust the folder. It asks as soon as a command names a place outside of the project, a variable or a program that Hex doesn't know as one that only reads.

**Always Run hidl test Here** holds for every command that begins with these two words, in every chat of this project folder, until you take it back with **Agents: Revoke Allowed Commands in This Project**. It is only offered in a trusted folder. In a line of several commands each one counts by itself: for `cargo fmt && cargo test` the button names both, and allows both. As soon as one of them can only be allowed once, that goes for the whole line, and there are only **Run It Once** and **No**. So it is with everything that sends or publishes something, deletes, or can't be taken back, such as `git push`, `cargo publish`, `npm run deploy`, `rm` or `curl`, and also with a command that writes into a file, reads outside of the project, or hands a script to Python, Node or a shell. In the mode **Plan Only**, a chat still runs nothing but commands that only read.

In the mode **Never Ask**, Hex says yes to everything for you, and Codex works without its sandbox. Choose that only where nothing can be lost.

Changing files includes making new ones and deleting them.

An agent plays a game of its own, without a window. What it presses goes only into that game, never to the mouse or the keyboard of the computer. As long as it has none, it may look into the one that you play, and pause it.

## What the tools can do in which language

| | HIDL | Rust, C, C++, C#, F#, Python, JavaScript, TypeScript, Go | D | Java |
|---|---|---|---|---|
| Errors, names, references, renaming, repairs | yes | with the language server that you have set up | with its language server | with its language server |
| Run tests | yes | yes | yes | yes |
| Look into a program with the debugger | yes | yes | yes | no |
| Look into a single test | yes | yes | no | no |
| Go back in time, measure functions and lines, evaluate a line without a running program | yes | no | no | no |
| Play the game, press its keys, take screenshots, change scenes | yes | no | no | no |

A debugger or a language server that is missing is named with the way to get it, and is only fetched after your click. In any other language an agent reads, searches and edits text and runs commands.

An extension of Hex can only be looked into through its tests.

## Agents that work for a chat

An agent can give parts of its work to other agents. They stand below its chat in the list, each with a chat of its own that you can open, and the tab **Agents** shows what each does, how long it took and what it changed. There are two kinds.

- **Agents of the program itself.** Claude Code, Codex and Antigravity can start some of their own. They run inside the program of the chat, and Hex shows what the program tells of them. Claude Code tells all of it. Codex doesn't say what the task was. Antigravity tells only the task and the steps, neither an answer nor how much was used.
- **Agents that Hex starts**, for each of the programs and for the local model, with the tool `agents`. Each has a program of its own, which may be another one than that of the chat, and knows nothing but its task. What Hex passes on to it is what it passes on to a chat, and it goes to the maker of that program.

**None of them may do more than the chat it works for.** The mode of the chat holds for all of them, and changing it changes theirs. What you allow in the chat holds for its agents as well, and what you allow an agent holds for that one alone. If an agent asks you something, the question says who asks, and its chat moves to **Needs Input**. In a folder that you don't trust Hex starts none.

At most eight work for a chat at once, which the setting **Maximum Parallel Agents** changes. Fewer do if the computer has too little free memory, because 2 GB of it always stay free. An agent that can't begin yet stands in the list from the start, says what it waits for, and begins by itself. If memory is that short and an agent that is done still has its program open, Hex ends that program. You can go on writing to the agent. An agent of an agent can't start others. When you stop a chat, its agents stop too. A command that an agent of Codex has already begun runs to its end. What they use counts for the chat and is shown for both.

What you write to an agent that runs inside the program of its chat goes to the chat, with the name of the agent in front, because none of the programs takes a message for one of its own agents. If the turn of a chat is over before its agents are done, it hears what they say once all of them are done, unless you have stopped it.

If an agent wants to change a file that another one has changed since it looked, it first hears what stands there now. That covers what is changed with the tools of Hex. The programs' own tools look after that in their own way.

`Agents: Restore Deleted Chats` restores a deleted chat with its agents until you delete the next one or close Hex.

## Temporary files

Each chat has a folder of its own for temporary files, in Hex's data folder. The program finds it in `TEMP`, `TMP` and `TMPDIR`, and Hex deletes it with the chat, or when you close Hex. On Windows `/tmp` in Git Bash is the folder for the temporary files of all programs, so Hex sends a command that would write there back to the agent and names the folder of the chat instead. You aren't asked about that. Reading there follows the same rule as every place outside of the project.

## Taking changes back

Undo in a chat takes back what the agent did in its last turn, and **Reject** what is in the list of changes. That covers the changes that the agent made with the tools of Hex or of its own program, and also those that a command made, such as a formatter that ran over your files. For that Hex reads what is in the project before the agent gets your message, and compares it afterwards. What you wrote yourself in the meantime stays, and if both of you changed the same lines, Hex undoes nothing and says which file it is. The other files of the turn can then be undone one by one.

There are limits to it.

- A file that Git ignores and that only a command changed isn't covered, nor is anything outside of the project.
- A file over 4 MB that a command changed or deleted can't be restored. It stays as it is, and Hex says so when you undo the turn.
- Your message waits ten seconds at most until the project has been read. If that takes longer, a change that a command makes at the very beginning may not be covered.
- If an agent writes a file while you have unsaved text in it, the tab gets both when they are in different lines, and yours stays unsaved. For the same lines Hex asks which one to keep.
- What another program saves during a turn, such as a second editor, counts as the agent's. What you type or save in Hex doesn't.
- If two chats run commands at the same moment, or a chat and an agent that Hex started for it, Hex can't tell for certain which of them changed a file. Such a file is marked in the list. Before Hex takes anything back there, it names the whole path and asks you, and only the lines of this chat go, as far as Hex can tell.
- What a command did beyond files, such as a commit, a package that it published or a program that it started, stays as it is.

## When a game stops

When a script fails or the game's program ends by itself while you play from Hex, Hex asks on a card whether an agent shall look for the reason and repair it.

- **Repair** starts a new chat in the mode **Ask Before Commands**, with the agent that you chose last. Its first message is what Hex knows about the crash, with the line that failed, the values in it and what was pressed before. The maker of the agent's program receives that, like everything else in a chat.
- **Always for This Project** does the same from now on without asking. The command `Agents: Toggle Automatic Repair for This Project` and the switch **Repair automatically** in the chat change it. Hex still asks when you have breakpoints in your scripts, because then you are looking for something yourself.
- **Not Now** leaves this project alone until you close Hex.

In this chat the agent may play the game and run its tests without asking, because you allowed that with the repair. Hex then looks for itself whether the repair holds. It plays the same inputs again, and a new test has to fail without the repair and pass with it. An agent has three tries and 150,000 tokens, not counting what it reads again from its maker's cache. Then Hex stops it and says how far it came. **Reject All** in the chat takes back every change that it made to files.

Nothing of this happens in a folder that you don't trust. While another chat works, the repair waits, and it stops if another chat changes a file that it has changed too. Which projects are repaired without asking is kept in Hex's own data folder, not in the project, so no project can switch it on for you.

## How the tools are reached

An agent's program gets the tools of Hex from a second program, `hex-ide --mcp`, which passes each call on to the window. The way there is a pipe of the system that only programs of your own user account can open. Hex opens no port for it, so nothing on the network and no web page can get there. The pipe is there as long as the program of an agent runs, which is up to ten minutes after its last work, and is closed after that. Each program gets a secret word of its own from Hex when it starts, and without one Hex answers nothing. The word is worth nothing any more once the program has ended.

## Programs that you start yourself

An agent in a terminal that you started yourself can use the tools of Hex too, if you switch on **Let Other Programs Use Hex's Tools** in the settings. It is off until you do. Such a program can then read and look, in the folders that are open in Hex, but not change or run anything. As long as the setting is on, the pipe stays open, and its address stands with a secret word in Hex's own data folder, where programs of your user account find it. Both are new each time Hex starts, and Hex removes them when you switch the setting off or close Hex. After a crash the next start removes them. `Agents: Connect External Agent (MCP)` shows the line that sets it up.

## What stays on this computer

- The chats, and what files held before an agent changed them, so that you can undo it. A chat is also saved while its agent works, so little is lost if the computer switches off. What is kept for undoing takes about 50 MB for each chat, and the last turn is kept even if it is larger.
- While you play a game from Hex, what you press in it, in `.hex/cache/last_run` of the project. Text in a field that hides it isn't written. The next run replaces the file. If the game's program ends by itself, it can be played again with that. It leaves the computer only when an agent asks about that crash.
- The screenshots that a tool of Hex gave to an agent, so that the chat can still show them. All chats together keep at most 200 MB of them.
- The screenshots that Hex makes for you after an agent has changed a scene, above **Changes**. For that it starts the game without a window and holds it at its first tick, only in a folder that you trust. **Follow Agent** switches that off for a project. The agent doesn't get them, and they count towards the same 200 MB.
- The names of the models that a program offered when it was started last, for the menu of a chat.

## No agents

**Turn Off All AI Features** in the settings switches off agents, chats, predictions and AI edits. It applies immediately: running agents are stopped, their programs end, and a local model that Hex has loaded is unloaded. The chats stay on this computer. A folder can't switch AI on again, a settings file that you import only if you agree to that separately, and an error in your settings file doesn't either.

`--no-ai` does the same for one session. To switch off only the agents, disable the module **Agentic Workspace** in the settings.
