namespace Hex.Core;

/// <summary>
/// An agent system as an extension says it is with hex.agent, Claude Code or Codex or whatever's next. It's picked for a
/// connection by what the client calls itself in its initialize, any of <paramref name="Clients"/> being in that name.
/// </summary>
/// <param name="Extension">The id of the extension that said it, which takes it away again when it's switched off.</param>
/// <param name="Budget">The characters a harness answer stays under for it when a call doesn't say, 0 for the usual.</param>
/// <param name="Instructions">What its agent is told as it connects, after what Hex tells every agent.</param>
/// <param name="Colour">Its own colour as #rrggbb, its badge's in the chats and the systems panel, null for one Hex picks.</param>
/// <param name="ColourOnLight">The same on a light theme where the dark one wouldn't read (Codex's white), null for <paramref name="Colour"/>.</param>
internal sealed record HexAgentProfile(string Id, string Name, string[] Clients, int Budget, string Instructions, string Extension,
    string? Colour = null, string? ColourOnLight = null);

/// <summary>
/// The agent profiles there are, said by extensions on the editor's thread and read from the pipe's as clients connect
/// and call, so it's swapped whole under a lock and read without one.
/// </summary>
internal static class HexAgentProfiles
{
    /// <summary>What a harness answer stays under when neither the call nor a profile says.</summary>
    public const int USUAL_BUDGET = 8000;

    /// <summary>
    /// <see cref="HARNESS_RULES"/> and where to put scratch files, the agent data folder's (see <see cref="HexData.AgentScratch"/>),
    /// which only this run knows. Agents left to choose made their notes, probes and test scripts in the person's home
    /// folder or the workspace. No apostrophes in it either.
    /// </summary>
    public static string HarnessRules()
    {
        // There before the agent is told of it, one told to use a folder that isn't there made its own somewhere else
        try
        {
            Directory.CreateDirectory(HexData.AgentScratch);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
        }

        return HARNESS_RULES + " Scratch files you make for yourself (notes, probes, test scripts, logs, screenshots) go in "
            + HexData.AgentScratch.Replace('\\', '/') + ", a folder Hex keeps for agents and clears, never in the home folder"
            + " or the workspace unless you are asked to put them there.";
    }

    public const string INLINE_GRAPHICS_RULES =
        "When the Graphics module is on, a closed ```svg block in your reply renders as a picture in the Hex chat. "
        + "You can also put a complete <svg> element on lines of its own. Use graphics when they make benchmark results, visual before-and-after comparisons, or diagrams easier to understand.";

    public const string GRAPHICS_TOOL_RULES =
        "Use hex_show_graphic when you have an image file or want an SVG in its own tool row. Pass SVG text (svg) or an image path (path), with optional caption and alt text. "
        + "Raster files still work when the Graphics module is off.";

    /// <summary>
    /// What an agent the Agents panel runs is told in its system prompt, where it weighs more than the server's
    /// instructions do. Agents left to themselves reached for the shell out of habit and read whole files to find one
    /// method, so this says which of Hex's tools does each of those better. The shell stays theirs, it's only second.
    /// No apostrophes in it, Codex takes it as a TOML literal string.
    /// </summary>
    public const string HARNESS_RULES =
        "You are running inside Hex, a code editor, and its harness is connected to you as the MCP server named hex. "
        + "The harness answers from a live index of the workspace, ranked, as path:line, in a fraction of the tokens and time a shell command or a whole file takes. "
        + "Reach for it first, the shell is still yours for whatever it does not cover.\n"
        + "- finding files, hex_files rather than ls, find, dir, Get-ChildItem or Glob\n"
        + "- searching text, hex_search rather than grep, rg, findstr, Select-String or Grep\n"
        + "- where a name is declared or used, hex_symbols and hex_refs\n"
        + "- what calls a function or what it calls, what implements or derives from something, renaming it everywhere, fixes for a line, "
        + "hex_calls, hex_implementations, hex_types, hex_rename and hex_fix, asked of its language server by name with no file open\n"
        + "- what files or folders are, hex_skim and hex_map rather than opening them\n"
        + "- reading code, hex_read with a symbol for one method or class, or start_line and end_line for a range\n"
        + "- changing files, hex_edit (old_string and new_string, no reading the file first) and hex_write for a whole file, rather than your own Read, Edit and Write. "
        + "hex_edit_symbol replaces a whole method or class by name. Their answers end with the errors the language server says of the file after\n"
        + "- builds, tests and other commands, hex_terminal_run, which waits and gives back the exit code and what was printed\n"
        + "- catching up on what changed, hex_changes with the generation the last answer ended with\n"
        + "- code outside the workspace (another repository, a library beside it), hex_workspace add puts its folder in, and the tools above reach it\n"
        + "- a decision only the person can make, hex_ask, a card with your options that waits for their answer\n"
        + "- more hands, hex_agent_spawn and hex_agent_wait start and wait for other agents of any system and model\n"
        + "- coordinating, keep the judgement yourself and start cheaper agents to explore, implement and test. hex_agent_wait wakes on their messages as well as when they finish, "
        + "hex_agent_send steers one as it works, hex_agent_message passes what one found to the others, and those you start report to you the same way\n"
        + "When a subagent of your own does the searching, tell it to use these tools too.\n"
        + "This holds for the whole session, not only its start. Long tasks drift back to the shell, so before any grep, rg, find, ls, cat, head, tail or sed -n "
        + "over the workspace, use the hex tool that does it instead.\n"
        + INLINE_GRAPHICS_RULES + " " + GRAPHICS_TOOL_RULES;

    /// <summary>
    /// What the agent of a chat is told about its title, its Plan tab and the agents working beside it. These rules
    /// are shared with the main agent through its system prompt and the instructions on its chat connection. They
    /// stay out of <see cref="HARNESS_RULES"/> because a provider's own subagents share that connection and could
    /// overwrite the main agent's title or plan. No apostrophes, as for the rules above.
    /// </summary>
    public const string PLAN_RULES =
        "Your chat has a Plan tab the user watches. When the user asks for a plan, publish the proposed steps with hex_plan_update and leave future work pending. "
        + "When carrying out a plan, mark the active step doing. As steps finish or become blocked, update them by ID and mark the next active step in the same call, "
        + "a blocked step with its reason in note. On resume, use hex_plan_read to recover your place. For a new task, replace the plan (merge false) with a new title, the finished steps are kept aside. The user can change the plan too, when told they did, hex_plan_read and keep their changes. A request for a plan authorizes planning. "
        + "Start implementation when the user requests it. A quick question or a one-step change needs no plan.\n"
        + "Other agents can be working in the same workspace at the same time. hex_agent_list shows every chat and the step it is doing, "
        + "hex_plan_read with a chat id reads the plan of one in your family. Before changing files another running agent is working on, "
        + "name the files in your step note and agree who goes first with hex_agent_message rather than editing over its work.\n"
        + "When your assigned task changes, call hex_agent_rename with just name to give your chat a short title for the new work. Keep the title for routine progress.";

    private static readonly Lock changing = new();
    private static volatile HexAgentProfile[] all = [];

    public static IReadOnlyList<HexAgentProfile> All => all;

    /// <summary>A profile said, one with the same id put in its place (where it was, so the panel's chips don't move about).</summary>
    public static void Set(HexAgentProfile profile)
    {
        lock (changing)
            all = all.Any(each => each.Id == profile.Id) ? [.. all.Select(each => each.Id == profile.Id ? profile : each)] : [.. all, profile];
    }

    /// <summary>Every profile an extension said taken away, as it's switched off or read again.</summary>
    public static void Forget(string extension)
    {
        lock (changing)
            all = [.. all.Where(each => each.Extension != extension)];
    }

    /// <summary>The profile for a client by what it said it was ("claude-code 2.1.0"), null for one nobody said.</summary>
    public static HexAgentProfile? For(string? client)
    {
        if (string.IsNullOrEmpty(client))
            return null;

        return all.FirstOrDefault(profile => profile.Clients.Any(name => name.Length > 0 && client.Contains(name, StringComparison.OrdinalIgnoreCase)));
    }

    /// <summary>The budget for a call, what it asked for, the client's profile's, or the usual.</summary>
    public static int BudgetFor(string? client, int? asked) =>
        Math.Clamp(asked ?? (For(client) is { Budget: > 0 } profile ? profile.Budget : USUAL_BUDGET), 400, 200_000);

    /// <summary>What a client is told as it connects, Hex's own and its profile's after it.</summary>
    public static string InstructionsFor(string? client, string usual) =>
        For(client) is { Instructions.Length: > 0 } profile ? $"{usual}\n\n{profile.Name}: {profile.Instructions}" : usual;
}
