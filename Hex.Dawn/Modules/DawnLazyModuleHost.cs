using Hex.Core.Modules;

namespace Hex.Dawn;

/// <summary>
/// Lightweight <see cref="IHexModuleHost"/> adapter used by <see cref="DawnScene"/> to register enabled modules
/// with <see cref="HexModules.RegisterHost(string, Func{IHexModuleHost})"/> so heavy module controllers defer
/// instantiation and setup until first on-demand activation via <see cref="HexModules.ActivateHost(string)"/>.
/// </summary>
internal sealed class DawnLazyModuleHost(
    string id,
    Action onActivate,
    Action? onDeactivate = null,
    Action<float>? onTick = null) : IHexModuleHost
{
    public string Id => id;
    public bool IsActive { get; private set; }

    public void Activate()
    {
        if (IsActive)
            return;
        IsActive = true;
        onActivate();
    }

    public void Deactivate()
    {
        if (!IsActive)
            return;
        IsActive = false;
        onDeactivate?.Invoke();
    }

    public void Tick(float dt)
    {
        if (IsActive)
            onTick?.Invoke(dt);
    }
}
