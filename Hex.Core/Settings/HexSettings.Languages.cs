using Horizon.HIDL;
using Horizon.HIDL.Runtime;

namespace Hex.Core;

internal sealed partial class HexSettings
{
    /// <summary>Where each language server is, by its name in language_servers.hor, for one that isn't the file's command on the PATH.</summary>
    public Dictionary<string, string> ServerPaths = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// What each language server is told beyond its catalog's settings, by its name, in the same shape (sections, then
    /// their keys), changed on its language's Settings page in the Language Servers window and laid over the catalog's
    /// as it starts.
    /// </summary>
    public Dictionary<string, System.Text.Json.Nodes.JsonObject> ServerSettings = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// Whether C#'s analyzersEnabled kept as true, what it was before Hex left it off, was moved to the new default once
    /// (HexLanguages.MoveOldAnalyzersDefault). Switched on after that, it stays on.
    /// </summary>
    public bool CSharpAnalyzersMoved;

    // The servers' own settings written the way the settings file has them, each server's an object of its sections
    internal HIDLObject ServerSettingsObject()
    {
        static IRuntimeValue Value(System.Text.Json.Nodes.JsonNode? node) => node switch
        {
            System.Text.Json.Nodes.JsonObject inside => Hidl(inside).ToValue(),
            System.Text.Json.Nodes.JsonArray items => new ListValue([.. items.Select(Value)]),
            System.Text.Json.Nodes.JsonValue value when value.TryGetValue(out bool flag) => Values.Bool(flag),
            System.Text.Json.Nodes.JsonValue value when value.TryGetValue(out int integer) => new NumberValue(integer),
            System.Text.Json.Nodes.JsonValue value when value.TryGetValue(out long large) => new NumberValue(large),
            System.Text.Json.Nodes.JsonValue value when value.TryGetValue(out float single) => new NumberValue(single),
            System.Text.Json.Nodes.JsonValue value when value.TryGetValue(out double number) => new NumberValue((float)number),
            System.Text.Json.Nodes.JsonValue value when value.TryGetValue(out string? text) => new StringValue(text),
            _ => new StringValue(string.Empty)
        };

        static HIDLObject Hidl(System.Text.Json.Nodes.JsonObject json)
        {
            var made = new HIDLObject();
            foreach (var (key, node) in json.OrderBy(pair => pair.Key, StringComparer.Ordinal))
                made.Add(key, Value(node));
            return made;
        }

        var all = new HIDLObject();
        foreach (var (name, told) in ServerSettings.Where(pair => pair.Value.Count > 0).OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase))
            all.Add(name, Hidl(told));
        return all;
    }

    /// <summary>
    /// Which language the files of a glob are, VS Code's files.associations, "*.weird" to python. The most specific
    /// glob wins (CodeLanguages.SetAssociations), plaintext for none.
    /// </summary>
    public Dictionary<string, string> FileAssociations = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// The default value of files.exclude in VS Code, the folders of other version controls and the litter of file browsers,
    /// gone from the explorer and from everything else.
    /// </summary>
    public static readonly string[] UsualFilesExclude = ["**/.git", "**/.svn", "**/.hg", "**/CVS", "**/.DS_Store", "**/Thumbs.db", "**/.vs"];

    /// <summary>
    /// The default value of search.exclude, what gets built and what package managers fetch, still in the explorer but not in
    /// quick open, Find in Files or the watcher. Old builds kept on purpose too.
    /// </summary>
    public static readonly string[] UsualSearchExclude = ["**/node_modules", "**/bin", "**/obj", "**/venv", "**/.venv", "**/__pycache__", "**/target",
        "**/dist", "**/.terraform", "**/.gradle", "**/.tox", "**/.pytest_cache", "**/Build History"];

    /// <summary>
    /// The globs of files.exclude and search.exclude (see HexExcludes). Each change is a new array and never one changed
    /// in place, a walk off the editor's thread goes by the one it started with.
    /// </summary>
    public string[] FilesExclude = UsualFilesExclude, SearchExclude = UsualSearchExclude;

    /// <summary>Whether the walk of the files leaves out what each .gitignore says as well, search.useIgnoreFiles.</summary>
    public bool SearchUseIgnoreFiles = true;

    /// <summary>Whether a file shown opens its folders in the explorer and picks its row there, explorer.autoReveal.</summary>
    public bool ExplorerAutoReveal = true;

    /// <summary>
    /// The language servers added in the settings, one a language, in the order they were added. One for a language
    /// language_servers.hor has a server for as well is used instead of that one (HexLanguages).
    /// </summary>
    public List<HexAddedServer> AddedServers = [];

    /// <summary>Whether Hex looks for new versions of the language servers on GitHub, once a day as it starts.</summary>
    public bool ServerUpdates = true;

    /// <summary>When it last looked (UTC, round trip), empty for never.</summary>
    public string ServersChecked = string.Empty;

    /// <summary>The newest version of each server it found, and the versions that were said not to be offered again.</summary>
    public Dictionary<string, string> ServerLatest = new(StringComparer.OrdinalIgnoreCase), ServerSkipped = new(StringComparer.OrdinalIgnoreCase);

    // Helper method to read an object of texts by name, replacing previous entries cleanly
    private static void Names(Dictionary<string, IRuntimeValue> values, string key, Dictionary<string, string> into)
    {
        if (!values.TryGetValue(key, out var value) || value is not ObjectValue named)
            return;

        into.Clear();
        foreach (var (name, said) in named.Properties)
        {
            if (said is StringValue { Value.Length: > 0 } text)
                into[name] = text.Value;
        }
    }

    // Helper method to read the language servers added in the settings, an object of them by their language
    private void ReadAddedServers(Dictionary<string, IRuntimeValue> values)
    {
        if (!values.TryGetValue("language_servers_added", out var value) || value is not ObjectValue added)
            return;

        static string[] Texts(ObjectValue of, string key) =>
            of.Properties.GetValueOrDefault(key) is ListValue list ? [.. list.Items.OfType<StringValue>().Select(item => item.Value)] : [];

        AddedServers.Clear();
        foreach (var (language, its) in added.Properties)
        {
            if (its is not ObjectValue server || server.Properties.GetValueOrDefault("command") is not StringValue { Value.Length: > 0 } command)
                continue;

            string name = server.Properties.GetValueOrDefault("name") is StringValue { Value.Length: > 0 } named ? named.Value : language;
            AddedServers.Add(new HexAddedServer(language, name, Texts(server, "extensions"), command.Value, Texts(server, "args")));
        }
    }

    // Helper method to write the added language servers, each its name, files, program and what it's started with
    private HIDLObject AddedServersObject()
    {
        static ListValue List(IEnumerable<string> texts) => new([.. texts.Select(text => (IRuntimeValue)new StringValue(text))]);

        var added = new HIDLObject();
        foreach (HexAddedServer server in AddedServers)
        {
            added.Add(server.Language, new HIDLObject()
                .Add("name", server.Name)
                .Add("extensions", List(server.Extensions))
                .Add("command", server.Command.Replace('\\', '/'))
                .Add("args", List(server.Arguments)));
        }

        return added;
    }

    // Helper method to write texts by name, in the order of their names
    private static HIDLObject Named(Dictionary<string, string> values, bool paths = false)
    {
        var named = new HIDLObject();
        foreach (var (name, value) in values.Where(pair => pair.Value.Length > 0).OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase))
            named.Add(name, paths ? value.Replace('\\', '/') : value);
        return named;
    }
}
