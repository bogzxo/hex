using System.Runtime.CompilerServices;

using Hex.Core.Modules;

[assembly: TypeForwardedTo(typeof(HexModuleId))]
[assembly: TypeForwardedTo(typeof(HexModuleDescriptor))]
[assembly: TypeForwardedTo(typeof(HexModuleCatalog))]

namespace Hex.Core.Modules;

/// <summary>Lifecycle contract for a runtime feature module.</summary>
public interface IHexModuleHost
{
    /// <summary>Module identifier matching its catalog definition.</summary>
    string Id { get; }

    /// <summary>Whether the host has active runtime state allocated.</summary>
    bool IsActive { get; }

    /// <summary>Activates the module lazily when first needed or toggled on. Simulation thread.</summary>
    void Activate();

    /// <summary>Releases runtime resources, timers, watchers and caches when disabled. Simulation thread.</summary>
    void Deactivate();

    /// <summary>Advances active module state on the simulation thread. Never called while inactive.</summary>
    void Tick(float dt);
}
