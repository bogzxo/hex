namespace Hex.Dawn;

/// <summary>
/// What the editor was started with, see <see cref="Program"/> for how each of them is asked for.
/// </summary>
/// <param name="Open">The file shown as Hex starts, the last of <paramref name="Files"/>, null for none.</param>
/// <param name="Workspace">The folder layouts are opened from and saved to until another one is browsed to.</param>
/// <param name="SelfTest">Whether the editor works through itself with a scripted pointer and prints how that went.</param>
/// <param name="Wheel">Whether the self-test waits for somebody to turn the real mouse wheel.</param>
/// <param name="Check">Layouts (or folders of them) to open, test and report on rather than edit.</param>
/// <param name="Exit">Whether the editor closes once its self-test or its checks are done.</param>
/// <param name="Exercise">Whether the layouts that are checked are changed, saved, opened again and put back as well.</param>
/// <param name="Scale">How big the editor draws itself, null for what it was left at the last time.</param>
/// <param name="Browse">Whether the editor starts by asking which layout to open.</param>
/// <param name="Watch">Whether the self-test goes slowly enough to follow, it is over in a few seconds otherwise.</param>
/// <param name="View">Which view the file that is opened comes up in, design, code or table, null for its usual.</param>
/// <param name="Console">Lines to run in the HIDL console once the file's values are in, the console up with them.</param>
/// <param name="Suites">Which parts of the self-test to run (layout, code, workspace, extensions, garbage), empty for all of them.</param>
/// <param name="Line">The line the file of Open is opened at, 1 for the first, 0 for wherever it was.</param>
/// <param name="Files">Every file the command line named, in its order, each at its line and column. The last is the one shown.</param>
/// <param name="Folder">The folder the workspace is, only its own tabs and backups brought back, null for the workspace of last time.</param>
/// <param name="Fresh">Whether the editor starts clean, no workspace, tabs, backups or last file brought back, settings and keys still read.</param>
/// <param name="Mcp">Whether the MCP server for agents is up for this run whatever the settings say, see DawnScene.Mcp.</param>
/// <param name="Face">The face to start in, dawn or noon (agentic), null for the one the workspace was left in.</param>
/// <param name="NoAi">Whether this run is without the agents whatever the settings say, see HexAi.</param>
/// <param name="Link">Whether Hex Link is on for this run whatever the settings say, see DawnScene.Link.</param>
/// <param name="WorkspaceFile">The named workspace to reopen after an update.</param>
/// <param name="ResumeUpdate">Whether to restore the workspace's tabs and sidebar when resuming after an update.</param>
/// <param name="SuppressWhatsChanged">Whether automation suppresses the startup release summary.</param>
/// <param name="LinkPort">The port Link listens on for this run, null for the link_port setting's.</param>
internal sealed record HexOptions(string? Open, string Workspace, bool SelfTest, bool Wheel, string[] Check, bool Exit, bool Exercise = false, float? Scale = null, bool Browse = false, bool Watch = false, string? View = null, string[]? Console = null, string[]? Suites = null, int Line = 0, string? Folder = null, bool Fresh = false, HexLaunchFile[]? Files = null, bool Mcp = false, string? Face = null, bool NoAi = false, bool Link = false, int? LinkPort = null, string? WorkspaceFile = null, bool ResumeUpdate = false, bool SuppressWhatsChanged = false);
