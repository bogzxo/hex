using Hex.Core;

namespace Hex.Photos;

// Hex Photos' settings, read out of the settings file Dawn writes (never written here) and followed: a change saved in
// Dawn's settings window comes to the viewer a fifth of a second after the last write of it.
internal sealed partial class PhotoScene
{
    private const double SETTINGS_SETTLE = 0.2;

    private HexSettings settings;
    private readonly string settingsPath;
    private readonly HexFileWatch settingsWatch = new();

    private void WatchSettings()
    {
        if (options.SelfTest || Path.GetDirectoryName(settingsPath) is not { Length: > 0 } where || !Directory.Exists(where))
            return;
        if (settingsWatch.Watch(where, Path.GetFileName(settingsPath), NotifyFilters.LastWrite | NotifyFilters.FileName | NotifyFilters.Size) is { } problem)
            Horizon.Logging.Log.Warning($"[Photos] The settings aren't followed, {problem}");
    }

    /// <summary>The settings file read again once a burst of writes has settled, and what changed applied.</summary>
    private void UpdateSettings()
    {
        if (!settingsWatch.TakeSettled(SETTINGS_SETTLE))
            return;

        HexSettings was = settings;
        settings = PhotoProgram.ReadSettings(settingsPath);

        // Pixel art wants every texel sharp, which is a texture of its own kind: made again
        if (was.PhotosSmooth != settings.PhotosSmooth)
        {
            textures.Clear();
            view.Picture = null;
            shownPath = null;
            Want();
        }

        ApplyLook();
        SettingsChanged(was);
    }
}
