using System.Runtime.Versioning;
using Microsoft.Win32;
using Horizon.HIDL.Runtime;
using Horizon.UI.Scripting;
using Horizon.UI.Components;

namespace Hex.Shell;

/// <summary>
/// The rows that put Hex into Windows itself, Open in Hex on Explorer's right click (<see cref="HexExplorerMenu"/>) and
/// Hex's folder on the user's PATH (<see cref="HexUserPath"/>), in both modes' settings in a section of their own under
/// Hex (<see cref="GROUP"/>), they sat at the end of the editor's files and had nothing to do with them. They're
/// nothing in the settings file, what they say is whether the registry has them, so a Hex that moved or a second copy
/// never shows a tick that isn't true. Off Windows there are no rows at all.
/// </summary>
public sealed class WindowsSource : ISettingsSource
{
    /// <summary>The section the rows are in, Hex's part of the window. It was the editor's, "editor" still finds them.</summary>
    public const string GROUP = "Hex · Windows";

    private readonly RegistryKey? registrationRoot;
    private readonly string? executable;
    private readonly (string Key, Func<bool> Installed, Func<bool, string?> Set, string What)[] rows;

    public WindowsSource() : this(null, System.Environment.ProcessPath) { }

    internal WindowsSource(RegistryKey? registrationRoot, string? executable)
    {
        this.registrationRoot = registrationRoot;
        this.executable = executable;
        if (!OperatingSystem.IsWindows() || executable is null)
        {
            rows = [];
            Settings = [];
            return;
        }
        rows =
        [
            ("explorer_menu", ExplorerMenuInstalled, SetExplorerMenu, "The Explorer menu"),
            ("file_types", FileTypesInstalled, SetFileTypes, "Open with file types"),
            ("user_path", () => HexUserPath.Installed, HexUserPath.Set, "The PATH")
        ];
        Settings = [.. rows.Select(row => new UISetting(row.Key, HexText.Get($"settings_catalog.{row.Key}_title"),
            UIFormKind.Flag, HexText.Get($"settings_catalog.{row.Key}_help"), GROUP, Keywords: KeywordsOf(row.Key)))];
    }

    // The words a row is found by besides its own, and "editor", the part the section was in
    private static string KeywordsOf(string key) =>
        $"{HexText.Strings.GetValueOrDefault($"settings_keywords.{key}", string.Empty)} editor".TrimStart();

    public string Section => SettingsSections.EDITOR;

    public IReadOnlyList<UISetting> Settings { get; }

    public IRuntimeValue? Get(string key) => Find(key) is { } row ? Values.Bool(row.Installed()) : null;

    // What Windows has isn't a key in the file, so a tick there never differs from a default value
    public bool IsModified(string key) => false;

    public void Set(string key, IRuntimeValue value)
    {
        if (Find(key) is { } row && value is BooleanValue on && on.Value != row.Installed() && row.Set(on.Value) is { } problem)
            Console.WriteLine($"[Hex] {row.What} didn't change, {problem}");
    }

    public void Reset(string key) => Set(key, Values.Bool(false));

    [SupportedOSPlatform("windows")]
    private bool ExplorerMenuInstalled() =>
        ReadIntegration((user, exe) => HexExplorerMenu.Installed(user, exe, HexExplorerMenu.Verb(HexVersion.Dev)));

    [SupportedOSPlatform("windows")]
    private bool FileTypesInstalled() =>
        ReadIntegration((user, exe) => HexFileTypes.Installed(user, exe, HexFileTypes.ProgId(HexVersion.Dev), HexFileTypes.Name(HexVersion.Dev)));

    [SupportedOSPlatform("windows")]
    private string? SetExplorerMenu(bool enabled) =>
        WriteIntegration((user, exe) => HexExplorerMenu.Set(user, exe, HexExplorerMenu.Verb(HexVersion.Dev),
            HexText.Get("settings_catalog.explorer_menu_verb"), enabled));

    [SupportedOSPlatform("windows")]
    private string? SetFileTypes(bool enabled) =>
        WriteIntegration((user, exe) => HexFileTypes.Set(user, exe, HexFileTypes.ProgId(HexVersion.Dev),
            HexFileTypes.Name(HexVersion.Dev), !HexVersion.Dev, enabled, enabled ? EditorFileTypes() : null));

    /// <summary>
    /// The kinds the editor puts itself in Open with for: the languages it knows, less the pictures while Hex Photos is on,
    /// which are Hex Photos' to open (its own ProgID) and only a tab of the editor's from inside it.
    /// </summary>
    internal static IEnumerable<string> EditorFileTypes() => EditorFileTypes(CodeLanguages.KnownExtensions(),
        Hex.Core.Modules.HexModules.IsEnabled(Hex.Core.Modules.PhotosModule.Id));

    internal static IEnumerable<string> EditorFileTypes(IEnumerable<string> known, bool photosOn) =>
        photosOn ? known.Where(extension => !Hex.Core.Photos.PhotoKinds.Windows.Contains(extension)) : known;

    [SupportedOSPlatform("windows")]
    private bool ReadIntegration(Func<RegistryKey, string, bool> read)
    {
        try { return read(registrationRoot ?? Registry.CurrentUser, executable!); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            return false;
        }
    }

    [SupportedOSPlatform("windows")]
    private string? WriteIntegration(Action<RegistryKey, string> write)
    {
        try
        {
            write(registrationRoot ?? Registry.CurrentUser, executable!);
            if (registrationRoot is null)
                HexFileTypes.NotifyShell();
            return null;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            return e.Message;
        }
    }

    private (string Key, Func<bool> Installed, Func<bool, string?> Set, string What)? Find(string key) =>
        Array.FindIndex(rows, row => row.Key == key) is var at and >= 0 ? rows[at] : null;
}
