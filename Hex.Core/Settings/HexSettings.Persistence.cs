using System.Globalization;

using Horizon.HIDL;
using Horizon.HIDL.Runtime;
using Horizon.Logging;
using Horizon.UI.Components;

namespace Hex.Core;

internal sealed partial class HexSettings
{
    /// <summary>Whether this system follows its own appearance unless told otherwise: a Mac, and Windows 11 (build 22000 on).</summary>
    public static bool FollowsSystemByDefault => OperatingSystem.IsMacOS() || OperatingSystem.IsWindowsVersionAtLeast(10, 0, 22000);

    /// <summary>
    /// Whether following the system has to be written as off into a settings file: on a system that follows by default,
    /// for a file that is there, when it was not decided before (<paramref name="decided"/>, a marker kept beside the
    /// file). A file that is not there is a new install and keeps the default, and nothing anywhere else has a default to
    /// keep off.
    /// </summary>
    public static bool ThemeFollowNeedsPin(bool follows, bool fileExists, bool decided) => follows && fileExists && !decided;

    private static void WriteAppearanceMarker(string path)
    {
        string marker = path + ".appearance";
        try
        {
            if (Path.GetDirectoryName(marker) is { Length: > 0 } folder)
                Directory.CreateDirectory(folder);
            if (!File.Exists(marker))
                File.WriteAllText(marker, "decided\n");
        }
        catch (Exception e)
        {
            Log.Warning($"[Hex] couldn't record the appearance for {path}: {e.Message}");
        }
    }

    /// <summary>Whether F5 says what a file printed and declared in the console of the terminal page rather than the output.</summary>
    public bool RunToTerminal;

    /// <summary>Where netcoredbg is, empty to look for it (DawnScene.Debugging).</summary>
    public string DebuggerPath = string.Empty;
    public bool DebugJustMyCode = true;
    public Dictionary<string, bool> ExceptionBreakpoints = new(StringComparer.Ordinal);

    /// <summary>The workspace file that was open last, empty for one that was never saved (kept in the settings folder instead).</summary>
    public string LastWorkspace = string.Empty;

    // The extensions that are switched off, by the name of their folder
    public HashSet<string> DisabledExtensions = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// Where the extensions that can be installed come from, a GitHub repository (owner/name, its main branch) or a folder
    /// on this machine laid out the same, a folder an extension.
    /// </summary>
    public string ExtensionCatalog = DEFAULT_CATALOG;

    /// <summary>The catalog Hex comes set to, the extensions of its own repository on GitHub.</summary>
    public const string DEFAULT_CATALOG = "bogzxo/hex-extensions";

    /// <summary>
    /// More places extensions are installed from beside <see cref="ExtensionCatalog"/>, each a GitHub repository
    /// (owner/name), a git repository by its URL or a folder on this machine. Listed in the order they were added, an
    /// extension that two of them have comes from the one higher up.
    /// </summary>
    public List<string> ExtensionSources = [];

    /// <summary>Every place extensions come from, the catalog first and then the ones added after it.</summary>
    public IEnumerable<string> AllExtensionSources() =>
        new[] { ExtensionCatalog }.Concat(ExtensionSources).Where(source => source.Length > 0).Distinct(StringComparer.OrdinalIgnoreCase);

    /// <summary>Whether Hex looks at the catalog for new versions of the extensions installed out of it, once a day as it starts.</summary>
    public bool ExtensionUpdates = true;

    /// <summary>When it last looked (UTC, round trip), empty for never.</summary>
    public string ExtensionsChecked = string.Empty;

    // The extensions that were installed out of the catalog, by the name of their folder, the ones offered updates
    public HashSet<string> CatalogExtensions = new(StringComparer.OrdinalIgnoreCase);

    // What every extension was told on its page of the settings, by the name of its folder and then of the setting.
    // Kept for one that isn't there any more as well, it might come back
    public Dictionary<string, Dictionary<string, IRuntimeValue>> ExtensionSettings = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>Error message from loading the settings file, if parsing or reading failed.</summary>
    internal string? LoadError { get; private set; }

    private readonly string? path;

    private const string MAC_SYSTEM_MOMENTUM = "macos_system_momentum";
    private sealed record StartupRead(string Path, string? Old, DateTime Written, DateTime OldWritten,
        Dictionary<string, IRuntimeValue>? Sections, Dictionary<string, IRuntimeValue>? Values);
    private static StartupRead? startupRead;

    /// <summary>Reads the user setting before SDL starts and passes the parsed settings to the first settings load.</summary>
    public static bool PrepareMacSystemMomentum()
    {
        string path = Horizon.UI.Components.TerminalFiles.Settings();
        string old = Path.Combine(HexHost.ProgramFolder, FILE);
        try
        {
            DateTime written = File.GetLastWriteTimeUtc(path);
            DateTime oldWritten = File.GetLastWriteTimeUtc(old);
            var sections = Horizon.UI.Components.SettingsSections.Read(path);
            var values = ReadEditorSection(sections, old);
            startupRead = new StartupRead(path, old, written, oldWritten, sections, values);
            return values is null || Flag(values, MAC_SYSTEM_MOMENTUM, true);
        }
        catch (Exception e)
        {
            Log.Warning($"[Hex] Could not read the macOS momentum setting: {e.Message}");
            return true;
        }
    }

    private static Dictionary<string, IRuntimeValue>? ReadEditorSection(Dictionary<string, IRuntimeValue>? all, string? old)
    {
        if (all is not null && all.ContainsKey(Horizon.UI.Components.SettingsSections.EDITOR))
            return Horizon.UI.Components.SettingsSections.Section(all, Horizon.UI.Components.SettingsSections.EDITOR);
        return old is not null && File.Exists(old)
            ? SettingsSections.ReadText(SettingsSections.ReadFileText(old))
            : null;
    }

    /// <param name="path">Where it is kept, null for settings that are never read or written (the editor testing itself).</param>
    /// <param name="old">The file the editor's settings were in before they were a section of Hex's one, read when the section isn't there yet.</param>
    /// <param name="pinAppearance">Whether to preserve the mode of an existing install or record a fresh install's default.</param>
    public HexSettings(string? path, string? old = null, bool pinAppearance = false)
    {
        this.path = path;
        if (path is null)
            return;

        try
        {
            // The editor's section of Hex's settings file, the extensions' beside it, or the old file of its own
            Dictionary<string, IRuntimeValue>? all, values;
            string? readError = null;
            if (startupRead is { } prepared && prepared.Path == path && (old is null || prepared.Old == old) &&
                ReferenceEquals(Interlocked.CompareExchange(ref startupRead, null, prepared), prepared) &&
                File.GetLastWriteTimeUtc(path) == prepared.Written &&
                (old is null || File.GetLastWriteTimeUtc(old) == prepared.OldWritten))
            {
                all = prepared.Sections;
                values = old is null && prepared.Old is not null ? ReadEditorSection(all, null) : prepared.Values;
            }
            else
            {
                all = Horizon.UI.Components.SettingsSections.TryRead(path, out readError);
                values = ReadEditorSection(all, old);
            }
            if (values is null && all is null)
            {
                if (readError is not null)
                {
                    LoadError = readError;
                    Log.Warning($"[Hex] {path} makes no sense and is left alone, the editor comes up as it is made: {readError}");
                }
                else if (pinAppearance && FollowsSystemByDefault && !File.Exists(path) && (old is null || !File.Exists(old)))
                {
                    WriteAppearanceMarker(path);
                }
                return;
            }

            values ??= new Dictionary<string, IRuntimeValue>(StringComparer.Ordinal);
            UpgradeAppearance(path, old, all, values, pinAppearance);

            var byExtension = all is not null && all.ContainsKey(Horizon.UI.Components.SettingsSections.EDITOR)
                ? Horizon.UI.Components.SettingsSections.Section(all, Horizon.UI.Components.SettingsSections.EXTENSIONS)
                : null;
            if (byExtension is null && values.TryGetValue("extension_settings", out var told) && told is ObjectValue inOld)
                byExtension = inOld.Properties;

            Dictionary<string, Dictionary<string, IRuntimeValue>>? parsedExtensions = null;
            if (byExtension is not null)
            {
                parsedExtensions = new(StringComparer.OrdinalIgnoreCase);
                foreach (var (id, its) in byExtension)
                {
                    if (its is not ObjectValue settingsOf)
                        continue;

                    var mapped = new Dictionary<string, IRuntimeValue>(settingsOf.Properties.Count, StringComparer.OrdinalIgnoreCase);
                    foreach (var (propKey, propValue) in settingsOf.Properties)
                        mapped[propKey] = propValue;
                    parsedExtensions[id] = mapped;
                }
            }

            userValues = new Dictionary<string, IRuntimeValue>(values, StringComparer.Ordinal);
            Apply(values);
            MigrateLocalAi();

            if (parsedExtensions is not null)
            {
                foreach (var (id, mapped) in parsedExtensions)
                    ExtensionSettings[id] = mapped;
            }
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            userValues.Clear();
            ExtensionSettings.Clear();
            LoadError = e.Message;
            Log.Warning($"[Hex] {path} makes no sense and is left alone, the editor comes up as it is made: {e.Message}");
        }
        finally
        {
            PublishAppearance(old);
        }
    }

    /// <summary>
    /// Applies the editor settings from a section, the keys it has and nothing else. Once for the user settings, then
    /// again for the workspace settings over them.
    /// </summary>
    private void Apply(Dictionary<string, IRuntimeValue> values)
    {
        foreach (HexSettingRow row in Rows)
            row.Read(this, values);
    }

    internal static float ScrollSpeedOf(float value) => float.IsFinite(value) ? Math.Clamp(value, 0.25f, 5) : 1;

    private static float Number(Dictionary<string, IRuntimeValue> values, string key, float otherwise) =>
        values.TryGetValue(key, out var value) && value is NumberValue number ? number.Value : otherwise;

    private static bool Flag(Dictionary<string, IRuntimeValue> values, string key, bool otherwise) =>
        values.TryGetValue(key, out var value) && value is BooleanValue flag ? flag.Value : otherwise;

    /// <summary>The globs of a list as they're kept, trimmed, what isn't a text or is empty left out and each once.</summary>
    public static string[] Patterns(ListValue list) =>
        [.. list.Items.OfType<StringValue>().Select(item => item.Value.Trim()).Where(pattern => pattern.Length > 0).Distinct(StringComparer.Ordinal)];

    /// <summary>
    /// The columns of the rulers out of what was typed, "80, 120" being 80 and 120. Anything that isn't a whole number
    /// from 1 to 500 is dropped, so "abc, 90" is just 90, and the same column twice is once.
    /// </summary>
    public static int[] ParseRulers(string said)
    {
        var columns = new List<int>();
        foreach (string part in said.Split([',', ' ', ';'], StringSplitOptions.RemoveEmptyEntries))
        {
            if (int.TryParse(part, NumberStyles.None, CultureInfo.InvariantCulture, out int column) && column is >= 1 and <= 500 && !columns.Contains(column))
                columns.Add(column);
        }

        return [.. columns];
    }

    /// <summary>The rulers written the way the row shows them and the file keeps them, "80, 120".</summary>
    public static string RulersText(int[] columns) => string.Join(", ", columns);

    private HIDLObject ExceptionBreakpointsObject()
    {
        var filters = new HIDLObject();
        foreach (var (name, enabled) in ExceptionBreakpoints.OrderBy(pair => pair.Key, StringComparer.Ordinal)) filters.Add(name, enabled);
        return filters;
    }

    /// <summary>Writes the settings to their file. Says what went wrong if they couldn't be, null if they could.</summary>
    public string? Save() => path is null ? null : WriteSections(SectionsForWrite()).Problem;

    /// <summary>Where the settings are kept, null for settings that are never written.</summary>
    public string? FilePath => path;

    private static readonly object WriteLock = new();

    // Merge sections and publish on one disk turn. The file text is only returned after a successful publication.
    internal (string? Text, string? Problem) WriteSections((string Name, HIDLObject Section)[] sections)
    {
        if (path is null)
            return (null, null);

        try
        {
            lock (WriteLock)
            {
                string text = SettingsSections.Write(path, sections);
                PublishSettings(path, text);
                return (text, null);
            }
        }
        catch (Exception e)
        {
            return (null, $"couldn't keep the settings for next time: {e.Message}");
        }
    }

    private void PublishSettings(string file, string text)
    {
        if (Path.GetDirectoryName(file) is { Length: > 0 } folder)
            Directory.CreateDirectory(folder);
        string? source = Volatile.Read(ref appearanceBackupSource);
        if (source is not null)
            BackupAppearance(file, source);
        DocumentFile.WriteWithRetry(file, text, new System.Text.UTF8Encoding(false));
        if (source is not null)
            Interlocked.CompareExchange(ref appearanceBackupSource, null, source);
    }

    // Snapshot the owned sections on the settings thread. Reading and retaining the terminal section belongs to the disk write.
    internal (string Name, HIDLObject Section)[] SectionsForWrite()
    {
        var extensions = new HIDLObject();
        foreach (string id in ExtensionSettings.Where(told => told.Value.Count > 0).Select(told => told.Key).Order(StringComparer.OrdinalIgnoreCase))
        {
            var its = new HIDLObject();
            foreach (var (key, value) in ExtensionSettings[id].OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase))
                its.Add(key, value);
            extensions.Add(id, its);
        }

        // Only values that differ from their default. A setting the workspace overrides is written with the user value,
        // the workspace value never ends up in here
        var settings = new HIDLObject();
        if (appearanceVersion is { } version)
            settings.Add(AppearanceMigration.VersionKey, version);
        foreach (var (key, value) in EditorValues())
        {
            // The languages files were set to by hand are a folder's, never the user's
            if (key == LANGUAGE_OVERRIDES)
                continue;

            IRuntimeValue? own = WorkspaceValues.ContainsKey(key) ? userValues.GetValueOrDefault(key) : value;
            if (own is not null && (!IsUsual(key, own) || (key == "theme_mode" && userValues.ContainsKey(key))))
                settings.Add(key, own);
        }

        // What the file had that is no setting of this Hex's is written back as it was: a newer Hex's setting, or a key
        // somebody mistyped and would rather find again than have vanish. Only what the rows write was written, so one
        // save by an older Hex dropped every setting a newer one had added
        foreach (var (key, value) in userValues.OrderBy(pair => pair.Key, StringComparer.Ordinal))
        {
            if (!IsKnown(key))
                settings.Add(key, value);
        }

        return [(SettingsSections.EDITOR, settings), (SettingsSections.EXTENSIONS, extensions)];
    }

    /// <summary>Every one of the editor's settings as it is now by its key, in the order the file has them.</summary>
    public Dictionary<string, IRuntimeValue> EditorValues() => EditorValues(Rows);

    private Dictionary<string, IRuntimeValue> EditorValues(HexSettingRow[] rows)
    {
        var written = new HIDLObject();
        foreach (HexSettingRow row in rows)
            row.Write(this, written);
        return written.ToValue().Properties;
    }
}
