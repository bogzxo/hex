namespace Hex.Core.Modules;

/// <summary>Metadata for an optional module. Runtime behavior is registered by module ID in each application.</summary>
public sealed record HexModule : HexModuleDescriptor
{
    public HexModule(string id, bool defaultEnabled = true, bool restartRequired = true,
        bool installerVisible = true, string? nativeLibrary = null, string[]? ownedFilePatterns = null,
        IReadOnlyList<ModuleSetting>? settings = null, IReadOnlyList<string>? requires = null)
        : base(id, $"module_{id}", $"modules.{id}_title", $"modules.{id}_help",
            defaultEnabled, restartRequired, nativeLibrary, ownedFilePatterns)
    {
        InstallerVisible = installerVisible;
        Settings = settings is null ? [] : Array.AsReadOnly(settings.ToArray());
        Requires = requires is null ? [] : Array.AsReadOnly(requires.ToArray());
    }

    public bool InstallerVisible { get; }
    public IReadOnlyList<ModuleSetting> Settings { get; }
}

/// <summary>Compatibility contract for callers that register a module descriptor for runtime gating.</summary>
public record HexModuleDescriptor(
    string Id,
    string SettingKey,
    string TitleKey,
    string HelpKey,
    bool DefaultEnabled = true,
    bool RestartRequired = true,
    string? NativeLibrary = null,
    string[]? NativeFilePatterns = null)
{
    /// <summary>Module IDs that must be active before this module can be used.</summary>
    public IReadOnlyList<string> Requires { get; init; } = [];

    /// <summary>Native archive file patterns owned by this module.</summary>
    public string[] OwnedNativeFiles => NativeFilePatterns ?? [];
}
