using Hex.Core;
using Hex.Core.Modules;

using Horizon.UI.Components;

namespace Hex.Dusk;

internal sealed partial class DuskScene
{
    private HexSettingsFollower? editorSettingsFollow;
    private Action<HexSettings>? followDuskSettingsPage;

    private void StartFollowingEditorSettings()
    {
        DisposeEditorSettings();
        if (options.SelfTest || host.Settings.Path is not { Length: > 0 } path)
            return;

        var follower = new HexSettingsFollower(path, shared, ReadWatchedEditorSettings);
        if (follower.Start() is { } problem)
        {
            follower.Dispose();
            Horizon.Logging.Log.Warning($"[Dusk] The editor settings aren't followed, {problem}");
            return;
        }

        editorSettingsFollow = follower;
        follower.Changed += FollowedEditorSettings;
    }

    private void DisposeEditorSettings()
    {
        if (editorSettingsFollow is not { } existing)
            return;

        existing.Changed -= FollowedEditorSettings;
        existing.Dispose();
        editorSettingsFollow = null;
    }

    private static HexSettings? ReadWatchedEditorSettings(string path) =>
        SettingsSections.TryRead(path, out _) is null ? null : new HexSettings(path);

    private void FollowedEditorSettings(SettingsChange change)
    {
        shared = change.Current;
        HexModules.ApplyLiveSettings(change.Previous, shared);
        ApplyEffects();
        ReadBackdrop(shared);
        followDuskSettingsPage?.Invoke(shared);
    }
}
