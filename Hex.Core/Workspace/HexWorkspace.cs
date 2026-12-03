
using System.Numerics;

using Horizon.HIDL;
using Horizon.HIDL.Library;
using Horizon.HIDL.Runtime;

namespace Hex.Core;

/// <summary>macOS Finder-style color tag bitmask attached to workspace files and folders.</summary>
[Flags]
internal enum HexFinderTag : byte
{
    None = 0,
    Red = 1 << 0,
    Orange = 1 << 1,
    Yellow = 1 << 2,
    Green = 1 << 3,
    Blue = 1 << 4,
    Purple = 1 << 5,
    Gray = 1 << 6
}

/// <summary>Authentic macOS Finder color definitions, names, and allocation-free bitmask lookups for <see cref="HexFinderTag"/>.</summary>
internal static class HexFinderTags
{
    private const byte ALL_MASK = (byte)(HexFinderTag.Red | HexFinderTag.Orange | HexFinderTag.Yellow | HexFinderTag.Green | HexFinderTag.Blue | HexFinderTag.Purple | HexFinderTag.Gray);

    /// <summary>All seven Finder color tags in canonical macOS order.</summary>
    public static readonly HexFinderTag[] All =
    [
        HexFinderTag.Red,
        HexFinderTag.Orange,
        HexFinderTag.Yellow,
        HexFinderTag.Green,
        HexFinderTag.Blue,
        HexFinderTag.Purple,
        HexFinderTag.Gray
    ];

    public static readonly Vector4 RedColor = HexColor(0xFF, 0x45, 0x3A);
    public static readonly Vector4 OrangeColor = HexColor(0xFF, 0x9F, 0x0A);
    public static readonly Vector4 YellowColor = HexColor(0xFF, 0xD6, 0x0A);
    public static readonly Vector4 GreenColor = HexColor(0x32, 0xD7, 0x4B);
    public static readonly Vector4 BlueColor = HexColor(0x0A, 0x84, 0xFF);
    public static readonly Vector4 PurpleColor = HexColor(0xBF, 0x5A, 0xF2);
    public static readonly Vector4 GrayColor = HexColor(0x8E, 0x8E, 0x93);

    // Precomputed bitmask-to-color-array lookup for all 128 valid masks so status-dot queries allocate nothing when idle.
    private static readonly Dictionary<byte, Vector4[]> ColorsByMask = BuildMaskCache();

    private static Vector4 HexColor(byte r, byte g, byte b) => new(r / 255.0f, g / 255.0f, b / 255.0f, 1.0f);

    private static Dictionary<byte, Vector4[]> BuildMaskCache()
    {
        var table = new Dictionary<byte, Vector4[]>(128);
        for (int mask = 0; mask <= ALL_MASK; mask++)
        {
            if (mask == 0)
            {
                table[0] = [];
                continue;
            }

            var colors = new List<Vector4>(7);
            foreach (HexFinderTag tag in All)
            {
                if (((HexFinderTag)mask & tag) != 0)
                    colors.Add(ColorOf(tag));
            }
            table[(byte)mask] = [.. colors];
        }

        return table;
    }

    /// <summary>Returns the display color for a single Finder tag flag.</summary>
    public static Vector4 ColorOf(HexFinderTag tag) => tag switch
    {
        HexFinderTag.Red => RedColor,
        HexFinderTag.Orange => OrangeColor,
        HexFinderTag.Yellow => YellowColor,
        HexFinderTag.Green => GreenColor,
        HexFinderTag.Blue => BlueColor,
        HexFinderTag.Purple => PurpleColor,
        HexFinderTag.Gray => GrayColor,
        _ => Vector4.Zero
    };

    /// <summary>Returns the display name of a single Finder tag flag.</summary>
    public static string NameOf(HexFinderTag tag) => tag switch
    {
        HexFinderTag.Red => "Red",
        HexFinderTag.Orange => "Orange",
        HexFinderTag.Yellow => "Yellow",
        HexFinderTag.Green => "Green",
        HexFinderTag.Blue => "Blue",
        HexFinderTag.Purple => "Purple",
        HexFinderTag.Gray => "Gray",
        _ => "None"
    };

    /// <summary>Parses a single Finder tag name (case-insensitive) into its flag.</summary>
    public static bool TryParseName(string? name, out HexFinderTag tag)
    {
        if (string.IsNullOrWhiteSpace(name))
        {
            tag = HexFinderTag.None;
            return false;
        }

        switch (name.Trim().ToLowerInvariant())
        {
            case "red": tag = HexFinderTag.Red; return true;
            case "orange": tag = HexFinderTag.Orange; return true;
            case "yellow": tag = HexFinderTag.Yellow; return true;
            case "green": tag = HexFinderTag.Green; return true;
            case "blue": tag = HexFinderTag.Blue; return true;
            case "purple": tag = HexFinderTag.Purple; return true;
            case "gray":
            case "grey": tag = HexFinderTag.Gray; return true;
            default: tag = HexFinderTag.None; return false;
        }
    }

    /// <summary>Returns the canonical lowercase names of every flag set in <paramref name="tags"/>.</summary>
    public static List<string> NamesOf(HexFinderTag tags)
    {
        var names = new List<string>(7);
        foreach (HexFinderTag tag in All)
        {
            if ((tags & tag) != 0)
                names.Add(NameOf(tag).ToLowerInvariant());
        }
        return names;
    }

    /// <summary>Returns the cached color array for a Finder tag bitmask without allocating.</summary>
    public static Vector4[] ColorsOf(HexFinderTag tags) => ColorsByMask[(byte)((byte)tags & ALL_MASK)];

    /// <summary>Toggles a tag flag on or off in a bitmask.</summary>
    public static HexFinderTag Toggle(HexFinderTag current, HexFinderTag tag) => (HexFinderTag)((byte)(current ^ tag) & ALL_MASK);

    /// <summary>Merges Finder tag colors with optional collaborator presence dots for an explorer row, allocating zero objects when only one source is active.</summary>
    public static IReadOnlyList<Vector4>? MergeExplorerDots(IReadOnlyList<Vector4>? presence, HexFinderTag tags)
    {
        byte mask = (byte)((byte)tags & ALL_MASK);
        bool hasPresence = presence is { Count: > 0 };
        if (mask == 0)
            return hasPresence ? presence : null;

        Vector4[] tagColors = ColorsByMask[mask];
        if (!hasPresence)
            return tagColors;

        return Combine(tagColors, presence!);
    }

    /// <summary>Merges Finder tag colors with tab presence dots, allocating zero objects when only one source is active.</summary>
    public static IReadOnlyList<Vector4> MergeTabDots(IReadOnlyList<Vector4>? presence, HexFinderTag tags)
    {
        byte mask = (byte)((byte)tags & ALL_MASK);
        bool hasPresence = presence is { Count: > 0 };
        if (mask == 0)
            return hasPresence ? presence! : [];

        Vector4[] tagColors = ColorsByMask[mask];
        if (!hasPresence)
            return tagColors;

        return Combine(tagColors, presence!);
    }

    private static Vector4[] Combine(Vector4[] tagColors, IReadOnlyList<Vector4> presence)
    {
        var combined = new Vector4[tagColors.Length + presence.Count];
        Array.Copy(tagColors, combined, tagColors.Length);
        for (int i = 0; i < presence.Count; i++)
            combined[tagColors.Length + i] = presence[i];
        return combined;
    }
}

/// <summary>
/// The folders the editor has open, VS Code style. Any number of them, from anywhere, their files in the explorer and
/// in reach of opening by name, finding across and checking. Which of their folders are opened up in the explorer and
/// which files were open go with them.
/// <para>
/// A workspace can be saved to a file (.hex-workspace, HIDL like everything else, paths next to it written relative to
/// it) and opened again, which is a project of somebody's. One that has never been saved is kept in the editor's
/// settings, so it is there again the next time the editor starts.
/// </para>
/// </summary>
internal sealed class HexWorkspace
{
    public const string EXTENSION = ".hex-workspace";

    /// <summary>The file it is saved in, null for one that never was.</summary>
    public string? FilePath { get; set; }

    /// <summary>The folders, full paths, in the order they were added.</summary>
    public List<string> Folders { get; } = [];

    /// <summary>The folders that are opened up in the explorer, full paths.</summary>
    public HashSet<string> Expanded { get; } = new(PlatformPaths.Comparer);

    /// <summary>The files that were open, full paths, the one on screen last.</summary>
    public List<string> OpenFiles { get; } = [];

    /// <summary>What it is called, after its file, or its one folder, or nothing much.</summary>
    public string Name
    {
        get
        {
            if (FilePath is { } file)
                return Path.GetFileNameWithoutExtension(file);
            if (Folders.Count != 1)
                return Folders.Count == 0 ? "no folders" : "untitled";

            return WorkspacePaths.FolderName(Folders[0]);
        }
    }

    public bool IsEmpty => Folders.Count == 0;

    /// <summary>The tabs of the terminal page as they were, the object TerminalSessions writes, null for none kept.</summary>
    public ObjectValue? Terminal { get; set; }

    /// <summary>What F5 and the Run button run, picked beside the button, null for the file on screen.</summary>
    public HexRunTarget? RunTarget { get; set; }

    /// <summary>Whether the explorer shows the solution rather than the folders, null for the solution when there's one only.</summary>
    public bool? SolutionView { get; set; }

    /// <summary>Whether the panel under the editor was left open, null for a workspace that never said (shut).</summary>
    public bool? Panel { get; set; }

    /// <summary>The solution the Solution view shows, a .sln or .slnx, null for the one at the top of the folders.</summary>
    public string? Solution { get; set; }

    /// <summary>What builds and runs build, Debug or Release (or what else the solution has).</summary>
    public string Configuration { get; set; } = DEBUG;

    /// <summary>The launch profile picked for each project that has one picked, by the project's file, what F5 and Ctrl+F5 start it with.</summary>
    public Dictionary<string, string> LaunchProfiles { get; } = new(PlatformPaths.Comparer);

    /// <summary>macOS Finder-style color tags assigned to workspace files and folders, keyed by full path.</summary>
    public Dictionary<string, HexFinderTag> FileTags { get; } = new(PlatformPaths.Comparer);

    public List<string> Watches { get; } = [];

    public const string DEBUG = "Debug";

    /// <summary>Adds a folder, unless it is in already. False for one that is.</summary>
    public bool Add(string folder)
    {
        string full = Path.TrimEndingDirectorySeparator(Path.GetFullPath(folder));
        if (Folders.Contains(full, PlatformPaths.Comparer))
            return false;

        Folders.Add(full);
        Expanded.Add(full);
        return true;
    }

    public bool Remove(string folder)
    {
        string full = Path.TrimEndingDirectorySeparator(Path.GetFullPath(folder));
        return Folders.RemoveAll(known => PlatformPaths.Comparer.Equals(known, full)) > 0;
    }

    /// <summary>The folder of the workspace a file is in, null if it is in none of them.</summary>
    public string? FolderOf(string path)
    {
        string full = Path.GetFullPath(path);
        return Folders.Where(folder => PlatformPaths.IsUnder(full, folder))
            .OrderByDescending(folder => folder.Length)
            .FirstOrDefault();
    }

    /* Saved and read again */

    /// <summary>Reads a workspace out of its file. Throws with what is wrong with it.</summary>
    public static HexWorkspace Load(string path)
    {
        string full = Path.GetFullPath(path);
        var workspace = new HexWorkspace { FilePath = full };
        workspace.Read(File.ReadAllText(full), Path.GetDirectoryName(full)!);
        return workspace;
    }

    /// <summary>Reads what a workspace says into this one, its paths relative to a folder.</summary>
    public void Read(string code, string relativeTo)
    {
        var runtime = new HIDLRuntime { Output = null };
        var (success, message) = runtime.Evaluate(code);
        if (!success)
            throw new Exception(message);

        if (runtime.UserScope.Lookup("workspace") is not ObjectValue { Properties: { } values })
            throw new Exception("a workspace file has to declare an object called workspace");

        Folders.Clear();
        Expanded.Clear();
        OpenFiles.Clear();

        Folders.AddRange(Paths(values, "folders").Select(path => WorkspacePaths.ReadFolder(path, relativeTo)).Distinct(PlatformPaths.Comparer));
        Expanded.UnionWith(Paths(values, "expanded").Select(path => WorkspacePaths.ReadFolder(path, relativeTo)));
        OpenFiles.AddRange(Paths(values, "open").Select(path => WorkspacePaths.Read(path, relativeTo)));
        Terminal = values.TryGetValue("terminal", out var terminal) && terminal is ObjectValue session ? session : null;
        RunTarget = HexRunTarget.From(values.GetValueOrDefault("run_target"), relativeTo);
        SolutionView = values.GetValueOrDefault("solution_view") is BooleanValue view ? view.Value : null;
        Panel = values.GetValueOrDefault("panel") is BooleanValue panel ? panel.Value : null;
        Solution = values.GetValueOrDefault("solution") is StringValue { Value.Length: > 0 } solution ? WorkspacePaths.Read(solution.Value, relativeTo) : null;
        Configuration = values.GetValueOrDefault("configuration") is StringValue { Value.Length: > 0 } configuration ? configuration.Value : DEBUG;

        Watches.Clear();
        Watches.AddRange(Paths(values, "watches").Select(expression => expression.Trim()).Where(expression => expression.Length > 0).Distinct(StringComparer.Ordinal));
        LaunchProfiles.Clear();
        if (values.GetValueOrDefault("launch_profiles") is ListValue profiles)
        {
            foreach (IRuntimeValue item in profiles.Items)
            {
                if (item is ObjectValue { Properties: var said } && said.GetValueOrDefault("project") is StringValue { Value.Length: > 0 } project && said.GetValueOrDefault("profile") is StringValue { Value.Length: > 0 } profile)
                    LaunchProfiles[WorkspacePaths.Read(project.Value, relativeTo)] = profile.Value;
            }
        }

        FileTags.Clear();
        if (values.GetValueOrDefault("file_tags") is ListValue taggedItems)
        {
            foreach (IRuntimeValue item in taggedItems.Items)
            {
                if (item is not ObjectValue { Properties: var said } || said.GetValueOrDefault("path") is not StringValue { Value.Length: > 0 } rawPath)
                    continue;

                HexFinderTag parsed = ReadFinderTags(said.GetValueOrDefault("tags"));
                if (parsed != HexFinderTag.None)
                    FileTags[WorkspacePaths.Read(rawPath.Value, relativeTo)] = parsed;
            }
        }
    }

    private static HexFinderTag ReadFinderTags(IRuntimeValue? value)
    {
        if (value is NumberValue number)
            return (HexFinderTag)((byte)number.Value & 0x7F);

        HexFinderTag mask = HexFinderTag.None;
        if (value is ListValue list)
        {
            foreach (IRuntimeValue entry in list.Items)
            {
                if (entry is StringValue name && HexFinderTags.TryParseName(name.Value, out HexFinderTag flag))
                    mask |= flag;
            }
            return mask;
        }

        if (value is StringValue text)
        {
            foreach (string part in text.Value.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
            {
                if (HexFinderTags.TryParseName(part, out HexFinderTag flag))
                    mask |= flag;
            }
        }

        return mask;
    }

    private static IEnumerable<string> Paths(Dictionary<string, IRuntimeValue> values, string key)
    {
        if (!values.TryGetValue(key, out var value) || value is not ListValue list)
            yield break;

        foreach (var item in list.Items)
        {
            if (item is StringValue text && text.Value.Length > 0)
                yield return text.Value;
        }
    }

    /// <summary>Writes the workspace to a file, which it is then saved in from then on.</summary>
    public void Save(string path)
    {
        string full = Path.GetFullPath(path);
        File.WriteAllText(full, Write(Path.GetDirectoryName(full)!));
        FilePath = full;
    }

    /// <summary>The workspace as HIDL, the paths under a folder written relative to it and the rest as they are.</summary>
    public string Write(string? relativeTo)
    {
        var workspace = new HIDLObject()
            .Add("folders", Paths(Folders, relativeTo))
            .Add("expanded", Paths([.. Expanded.Order(StringComparer.OrdinalIgnoreCase)], relativeTo))
            .Add("open", Paths(OpenFiles, relativeTo));
        if (Watches.Count > 0) workspace.Add("watches", new ListValue([.. Watches.Select(expression => (IRuntimeValue)new StringValue(expression))]));
        if (RunTarget is { } target)
            workspace.Add("run_target", target.Said(relativeTo));
        if (Terminal is { } session)
            workspace.Add("terminal", session);
        if (SolutionView is { } view)
            workspace.Add("solution_view", view);
        if (Panel is { } panel)
            workspace.Add("panel", panel);
        if (Solution is { } solution)
            workspace.Add("solution", WorkspacePaths.Write(solution, relativeTo));
        if (Configuration != DEBUG)
            workspace.Add("configuration", Configuration);
        if (LaunchProfiles.Count > 0)
        {
            workspace.Add("launch_profiles", new ListValue([.. LaunchProfiles.OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase)
                .Select(pair => (IRuntimeValue)Natives.Object(("project", new StringValue(WorkspacePaths.Write(pair.Key, relativeTo))), ("profile", new StringValue(pair.Value))))]));
        }
        if (FileTags.Count > 0)
        {
            var writtenTags = FileTags.Where(pair => pair.Value != HexFinderTag.None)
                .OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase)
                .Select(pair => (IRuntimeValue)Natives.Object(
                    ("path", new StringValue(WorkspacePaths.Write(pair.Key, relativeTo))),
                    ("tags", new ListValue([.. HexFinderTags.NamesOf(pair.Value).Select(name => (IRuntimeValue)new StringValue(name))]))))
                .ToList();
            if (writtenTags.Count > 0)
                workspace.Add("file_tags", new ListValue(writtenTags));
        }

        return new HIDLDocument()
            .Comment("A workspace of Hex.Dawn, the folders it has open. Open it with File, Open workspace.")
            .Let("workspace", workspace)
            .Write();
    }

    // paths as a list, the ones under a folder relative to it
    private static ListValue Paths(IReadOnlyList<string> paths, string? relativeTo)
    {
        var written = new List<IRuntimeValue>();
        foreach (string path in paths)
            written.Add(new StringValue(WorkspacePaths.Write(path, relativeTo)));

        return new ListValue(written);
    }
}
