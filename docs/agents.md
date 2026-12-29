# Agents: Processes, Data Flow, and Permissions

Documents which external processes Hex launches for the Agentic workspace, what project data they receive, where it goes, and what safety controls apply.

## Agent Processes

| Agent | Executable | Data recipient |
|---|---|---|
| Claude Code | `claude` | Anthropic |
| Codex | `codex` | OpenAI |
| Antigravity | `agy` | Google |
| Local | `llama-server` (`llama.cpp`) | Local machine only |

- **External CLIs:** Hex never installs or modifies `claude` ([Claude Code](https://code.claude.com/docs/en/setup)), `codex` ([Codex](https://learn.chatgpt.com/docs/codex/cli)), or `agy` ([Antigravity](https://antigravity.google/docs/install/?tab=cli)); if missing, Hex links to the vendor page. You install them under the vendor's terms and use your own login, plan, or API key.
- **No credential access:** Hex has no sign-in for these providers, never asks for their passwords or keys, and never reads their credential files. To check login state, Hex runs `claude auth status` (checking exit status only); Codex and Antigravity report auth status on startup. If unsigned, Hex offers to open the CLI unaltered in the terminal so you handle its prompts directly before any session begins.
- **Pre-start:** Hex starts the agent CLI in the project directory when you begin typing (`claude` with JSON stdio, `codex app-server`, or `agy acp`).
- **Claude MCP startup:** Hex sets `CLAUDE_CODE_MCP_STARTUP_WAIT_MS` unless already configured, so slow MCP servers don't stall messages.
- **No draft transmission:** **Nothing you type is sent until you submit.**
- **Idle timeout:** the process stays alive with the chat and exits after 10 minutes idle, or earlier if more than 4 idle processes are open.
- **Shutdown:** closing the chat or Hex terminates the process and its children immediately, even on forced exit; the next message resumes the session.
- **Local models:** Hex drives `llama-server` on loopback (localhost-only, or reuses an already running local instance) for up to 60 tool rounds per turn, passing the same tools and trusted-folder `AGENTS.md`/`CLAUDE.md` instructions as context allows.
- **Untrusted folders:** Discovery checks CLI versions only. **Hex never starts `claude`, `codex`, or `agy` in an untrusted folder without asking first** (critical because `claude` skips its own folder-trust prompt when launched non-interactively).

## Data Sent to Agents

- **Prompt and `@` mentions:** your message plus referenced file/symbol/entity names and locations (the agent reads contents itself). When resuming without a native session (for example, duplicated chats), up to 60,000 characters of prior transcript are included.
- **Session preamble (once per session):** Hex tool descriptions, a project overview (file paths and line counts, or per-type counts in large folders; `.gitignore` excluded), and the list of Hex's built-in HIDL/Horizon skill names from the `skills` folder beside Hex (read on demand via `docs`; nothing is written to your project unless you run `Agents: Add Agent Skills to Project`, which copies to `.agents/skills` and `.claude/skills` with overwrite confirmation).
- **Session settings:** active permission mode, model, and reasoning effort.
- **Tool responses (only when called):** open buffer text (saved or unsaved), diagnostics/types, Git status, test/build results, debugger values, scene data, and game logs, inputs, and screenshots.

External agent CLIs forward this context—plus any files they read or command output they capture directly—to their provider under the CLI's own settings. Hex itself never transmits chats elsewhere.

**AI Edit** (**Ctrl+I**) and inline completions are separate: they send code around the cursor to the model configured in Settings (local unless you specify a remote endpoint).

## Permissions and Approval Modes

| Mode | Read / inspect | Edit files and scenes | Run tests, builds, and games |
|---|---|---|---|
| **Plan Only** | Yes | No | No |
| **Ask First** | Yes | Prompts | Prompts |
| **Ask Before Commands** | Yes | Yes | Prompts |
| **Approval by Model** | Yes | Yes | Yes |
| **Never Ask** | Yes | Yes | Yes |

- Hex forwards the active mode to the CLI's own tools as well.
- Pending approval prompts appear inline and as corner cards; **No** is always last and bound to **Enter**.
- Session grants (**Allow All Changes in This Chat**, **Allow the Tests in This Chat**, **Allow the Game in This Chat**) apply until the chat is cleared or closed, or Hex exits.
- When a subagent prompts, the button says **for This Agent** and applies only to that subagent.
- Session grants exclude hidden folders such as `.git` and are never written to CLI config files.
- Editing files includes creating and deleting them.
- **Approval by Model** (Claude Code and Codex) asks a second provider model to evaluate shell commands before execution.
- **That model can make mistakes—use Approval by Model only in a recoverable project.**
- Approval by Model is never enabled by default; unresolved commands and debugger evaluations still prompt you, and all other modes disable provider auto-judging.
- In trusted folders, Hex auto-approves known project-local read-only commands (`ls`, `rg left scripts | head`, `Get-Content project.hor`, and read-only loops).
- Any command using a path outside the project, a variable, or an unknown executable prompts you.
- In trusted folders, **Always Run `<cmd>` Here** allows commands starting with those tokens across all chats in that project until revoked via `Agents: Revoke Allowed Commands in This Project`.
- Chained commands evaluate every segment (`cargo fmt && cargo test` names and allows both).
- **If any segment writes or deletes files, reads outside the project, sends or publishes data (`git push`, `cargo publish`, `npm run deploy`, `rm`, `curl`), or runs a Python, Node, or shell script, only Run It Once and No are offered.**
- In **Plan Only**, only read-only commands can run.
- In **Never Ask**, Hex auto-approves all actions and **disables Codex's sandbox—use only where nothing can be lost.**
- Agents launch their own headless game instance and never touch the OS mouse or keyboard.
- When an agent has no game instance of its own, it may inspect and pause your active play session.

## Tool Capabilities by Language

| Capability | HIDL | Rust, C/C++, C#, F#, Python, JS/TS, Go | D | Java |
|---|---|---|---|---|
| Diagnostics, symbols, refs, rename, fixes | Yes | With configured LSP | With LSP | With LSP |
| Run tests | Yes | Yes | Yes | Yes |
| Debugger inspection | Yes | Yes | Yes | Yes |
| Debug single test | Yes | Yes | No | Yes |
| Time-travel, profiling, offline eval | Yes | No | No | No |
| Headless game play, input, screenshots, scenes | Yes | No | No | No |

Missing debuggers or language servers display install instructions and download only on click. Other languages support text read/search/edit and commands. Hex extensions are inspected via tests only.

## Subagents

Agents can spawn nested subagents (visible under the parent chat and in the **Agents** tab with status, duration, and diffs):

- **CLI-native subagents:** run inside the parent CLI. Visibility varies by vendor (Claude Code reports full details; Codex omits the task prompt; Antigravity reports task and steps without final output or usage).
- **Hex-managed subagents (`agents` tool):** launch a separate process (any enabled CLI or local model) with only its assigned task; data goes to that subagent's provider.

Constraints:

- **Privilege ceiling:** subagents can't exceed the parent chat's mode (changing the parent mode updates subagents). Parent grants apply to subagents; subagent grants apply only to that subagent. Subagent prompts label the requester and move the chat to **Needs Input**. No subagents start in untrusted folders.
- **Limits:** up to 8 concurrent subagents per chat (configured via **Maximum Parallel Agents**), throttled to keep at least 2 GB RAM free (idle finished subagent processes are evicted first; queued subagents auto-start). Subagents can't spawn further subagents. Stopping a chat stops its subagents (in-flight Codex commands run to completion). Usage counts toward both parent and subagent.
- **Messaging & conflicts:** replying to a CLI-native subagent routes to the parent chat prefixed with the subagent name; parent chats receive subagent results once all finish unless stopped. Hex's tools detect stale edits by another agent and return current file content first (CLI-native tools handle conflicts independently).
- `Agents: Restore Deleted Chats` restores the last deleted chat (and its subagents) until the next deletion or exit.

## Temporary Files

Each chat gets an isolated temp folder under Hex's data directory (`TEMP`, `TMP`, `TMPDIR`), deleted when the chat or Hex closes. On Windows, Git Bash commands targeting shared `/tmp` for writes are rejected back to the agent with the chat's temp path instead (without prompting); reads follow standard outside-project rules.

## Reverting Changes

Chat **Undo** reverts the last turn; **Reject** reverts entries in **Changes**, covering both Hex tools and shell commands (Hex snapshots the project before each prompt and diffs afterward). Your concurrent edits are preserved; same-line conflicts block auto-revert and name the file so other files can be reverted individually.

**Limits:**

- Gitignored files modified only by shell commands, and files outside the project, aren't tracked.
- Files >4 MB modified or deleted by commands can't be restored (left untouched with a notice on undo).
- Pre-turn snapshotting times out after 10 seconds; early command writes may be missed if exceeded.
- Agent writes to tabs with unsaved edits merge non-overlapping lines (remaining unsaved) and prompt on same-line conflicts.
- External editor saves during a turn are attributed to the agent (your Hex edits aren't).
- Files modified concurrently by two chats or a parent and Hex-managed subagent are flagged; reverting prompts with the full path and removes only that chat's lines on a best-effort basis.
- Side effects outside project files (Git commits, published packages, spawned processes) aren't reverted.

## Automatic Crash Repair

When a script faults or a game process exits abnormally during play from Hex, a notification offers:

- **Repair:** starts an **Ask Before Commands** chat on your last-used agent containing the failure line, live values, and recent inputs (sent to that agent's provider).
- **Always for This Project:** enables automatic repair (`Agents: Toggle Automatic Repair for This Project` or **Repair automatically** toggle; still prompts when breakpoints are set). Stored in Hex's data directory so projects can't enable it themselves.
- **Not Now:** suppresses prompts for this project until Hex closes.

Repair chats auto-allow running the game and tests, verify fixes by replaying inputs and checking that a new test fails before and passes after the fix, and stop after 3 attempts or 150,000 non-cached tokens (**Reject All** reverts all file edits). Disabled in untrusted folders; waits while another chat is active and aborts if another chat edits the same file.

## Local Tool Transport (MCP)

Agent CLIs reach Hex via `hex-ide --mcp` over a per-user OS named pipe—no network port is opened, blocking network and browser access. Each spawned CLI receives a unique per-process secret token invalidated on exit; the pipe closes when the CLI exits (up to 10 minutes idle).

External terminal agents can connect read-only to open folders when **Let Other Programs Use Hex's Tools** is enabled in Settings (off by default; `Agents: Connect External Agent (MCP)` prints setup instructions). The pipe address and per-session token are stored in Hex's user-private data folder, regenerated on each launch, and deleted on disable, exit, or post-crash restart.

## Local Storage

- **Chats & undo snapshots:** persisted continuously in Hex's data folder (~50 MB undo budget per chat; the latest turn is always retained even if larger).
- **Crash replay log:** `.hex/cache/last_run` records game inputs (excluding password/masked fields), overwritten each run; leaves the machine only if you trigger **Repair**.
- **Screenshots:** agent tool screenshots and post-edit scene previews above **Changes** (captured headlessly at tick 0 in trusted folders; toggle per project via **Follow Agent**; never sent to the agent) share a 200 MB total cap.
- **Model cache:** the models that each program listed last, with descriptions and effort levels.
- **Model choices:** the models used last and the defaults for programs and projects (by folder path).

## Disabling AI

Enable **Turn Off All AI Features** in Settings (or launch with `--no-ai` for one session) to disable agents, chats, predictions, and AI Edit immediately: running agents stop, processes exit, and loaded local models unload (saved chats remain local). Projects can't re-enable AI, imported settings require separate confirmation, and corrupt settings files never re-enable it. To disable only the Agentic workspace, turn off the **Agentic Workspace** module in Settings.
