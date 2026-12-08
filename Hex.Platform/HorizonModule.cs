namespace Hex.Core.Modules;

/// <summary>The optional Horizon engine integration module: embedded game preview viewport, hot reload, and live inspection.</summary>
public static class HorizonModule
{
    public const string Id = "horizon";
    public const string Section = "Hex · Horizon";

    public static readonly ModuleChoice PreviewTransport = new(
        "horizon_preview_transport",
        "auto",
        Section,
        Array.AsReadOnly(new[] { "auto", "shared_memory", "vulkan_shared" }));

    public static readonly ModuleChoice HotReload = new(
        "horizon_hot_reload",
        "on_save",
        Section,
        Array.AsReadOnly(new[] { "on_save", "manual", "off" }));

    public static readonly ModuleFlag AudioInPreview = new("horizon_audio_in_preview", true, Section);
    public static readonly ModuleFlag ShowGizmos = new("horizon_show_gizmos", false, Section);

    public static HexModule Definition { get; } = new(
        Id,
        defaultEnabled: true,
        restartRequired: true,
        settings: [PreviewTransport, HotReload, AudioInPreview, ShowGizmos]);
}
