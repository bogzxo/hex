using Hex.Core.Modules;

using Horizon.HIDL;
using Horizon.HIDL.Runtime;

namespace Hex.Core;

/// <summary>A named effective value the settings follower can compare without writing a settings file.</summary>
internal sealed record SettingProbe(string Key, Func<HexSettings, HexSettings, bool> Differs)
{
    public static SettingProbe For<T>(string key, Func<HexSettings, T> read) =>
        new(key, (previous, current) => !EqualityComparer<T>.Default.Equals(read(previous), read(current)));

    public static SettingProbe For<T>(ModuleSetting<T> setting) => For(setting.Key, settings => settings.Get(setting));

    // Its disk form can protect a legacy clear value. Compare the effective value directly.
    private const string PredictionKey = "edit_predictions_api_key";

    private static volatile EditorProbes? cachedEditorProbes;

    public static IReadOnlyList<SettingProbe> EditorRows()
    {
        HexSettingRow[] rows = HexSettings.Rows;
        if (cachedEditorProbes is { } cached && ReferenceEquals(cached.Rows, rows))
            return cached.Probes;

        SettingProbe[] probes = [.. rows.Select(row => row.Key == PredictionKey
            ? For(PredictionKey, settings => settings.EditPredictionsApiKey)
            : ForRow(row.Key))];
        cachedEditorProbes = new(rows, probes);
        return probes;
    }

    private sealed record EditorProbes(HexSettingRow[] Rows, SettingProbe[] Probes);

    private static SettingProbe ForRow(string key) =>
        new(key, (previous, current) => !Same(previous.ValueOf(key), current.ValueOf(key)));

    private static bool Same(IRuntimeValue? previous, IRuntimeValue? current)
    {
        if (previous is null || current is null)
            return previous is null && current is null;

        try
        {
            return HIDLWriter.Write(previous) == HIDLWriter.Write(current);
        }
        catch (NotSupportedException)
        {
            return false;
        }
    }
}

internal sealed record SettingsChange(HexSettings Previous, HexSettings Current, IReadOnlyList<string> Keys);

/// <summary>Follows effective settings on the application's simulation thread.</summary>
internal sealed class HexSettingsFollower(string path, HexSettings current, Func<string, HexSettings?> read,
    IReadOnlyList<SettingProbe>? probes = null) : IDisposable
{
    private const double SettleSeconds = 0.2;
    private readonly HexFileWatch watch = new(wakeAfterQuietSeconds: SettleSeconds);
    private HexSettings previous = current.Snapshot();

    /// <summary>Raised by Tick or Reload, on the caller's thread, when a watched value changed.</summary>
    public event Action<SettingsChange>? Changed;

    public string? Start()
    {
        string fullPath = Path.GetFullPath(path);
        return watch.Watch(Path.GetDirectoryName(fullPath)!, Path.GetFileName(fullPath),
            NotifyFilters.LastWrite | NotifyFilters.FileName | NotifyFilters.Size);
    }

    public void Tick()
    {
        if (watch.TakeSettled(SettleSeconds))
            Reload();
    }

    /// <summary>Reads immediately after an in-app write. The later watcher notification then sees no change.</summary>
    public bool Reload()
    {
        if (read(path) is not { } now)
            return false;

        HexSettings was = previous;
        List<string>? changed = null;
        foreach (SettingProbe probe in probes ?? SettingProbe.EditorRows())
            if (probe.Differs(was, now))
                (changed ??= []).Add(probe.Key);

        if (changed is null)
            return false;

        previous = now.Snapshot();
        Changed?.Invoke(new(was, now, changed));
        return true;
    }

    public void Dispose() => watch.Dispose();
}
