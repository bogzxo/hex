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
    internal const string PredictionKey = "edit_predictions_api_key";

    private static volatile EditorProbes? cachedEditorProbes;

    public static IReadOnlyList<SettingProbe> EditorRows()
    {
        HexSettingRow[] rows = HexSettings.Rows;
        if (cachedEditorProbes is { } cached && ReferenceEquals(cached.Rows, rows))
            return cached.Probes;

        SettingProbe[] probes = [.. rows.Select(row => row.Key == PredictionKey
            ? For(PredictionKey, settings => settings.EditPredictionsApiKey)
            : ForRow(row))];
        cachedEditorProbes = new(rows, probes);
        return probes;
    }

    private sealed record EditorProbes(HexSettingRow[] Rows, SettingProbe[] Probes);

    private static SettingProbe ForRow(HexSettingRow row) =>
        new(row.Key, (previous, current) => !ReferenceEquals(previous, current) && !Same(previous.ValueOf(row), current.ValueOf(row)));

    internal static bool Same(IRuntimeValue? previous, IRuntimeValue? current)
    {
        if (ReferenceEquals(previous, current))
            return true;
        if (previous is null || current is null)
            return false;

        return (previous, current) switch
        {
            (BooleanValue a, BooleanValue b) => a.Value == b.Value,
            (StringValue a, StringValue b) => string.Equals(a.Value, b.Value, StringComparison.Ordinal),
            (NumberValue a, NumberValue b) => a.Value == b.Value,
            _ => SameWritten(previous, current)
        };
    }

    private static bool SameWritten(IRuntimeValue previous, IRuntimeValue current)
    {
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
    private Dictionary<string, IRuntimeValue>? previousValues = probes is null ? current.EditorValues() : null;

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
        if (probes is not null)
        {
            foreach (SettingProbe probe in probes)
                if (probe.Differs(was, now))
                    (changed ??= []).Add(probe.Key);
        }
        else if (!ReferenceEquals(was, now))
        {
            Dictionary<string, IRuntimeValue> wasValues = previousValues ??= was.EditorValues();
            Dictionary<string, IRuntimeValue> nowValues = now.EditorValues();
            foreach (HexSettingRow row in HexSettings.Rows)
            {
                string key = row.Key;
                bool differs = key == SettingProbe.PredictionKey
                    ? !string.Equals(was.EditPredictionsApiKey, now.EditPredictionsApiKey, StringComparison.Ordinal)
                    : !SettingProbe.Same(wasValues.GetValueOrDefault(key), nowValues.GetValueOrDefault(key));
                if (differs)
                    (changed ??= []).Add(key);
            }
            if (changed is not null)
                previousValues = nowValues;
        }

        if (changed is null)
            return false;

        previous = now.Snapshot();
        Changed?.Invoke(new(was, now, changed));
        return true;
    }

    public void Dispose() => watch.Dispose();
}
