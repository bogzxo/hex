namespace Hex.Core.Modules;

/// <summary>
/// Entry point implemented by every dynamically loadable managed Hex module assembly
/// (<c>Hex.Module.*</c>). Discovered via <see cref="HexModuleManifest.EntryType"/> and invoked
/// only when the module is enabled for the current session.
/// </summary>
public interface IHexModuleEntry
{
    /// <summary>Stable module identifier matching <see cref="HexModuleManifest.Id"/> and <see cref="HexModuleId"/>.</summary>
    string Id { get; }

    /// <summary>Registers the module's factories and services with the host registries.</summary>
    void Register();
}
