using Horizon.UI.Components;

namespace Hex.Shell;

/// <summary>
/// The default photo viewer's row of Hex · Photos (<see cref="EditorSettingsCatalog.PHOTOS_DEFAULT"/>) in both modes'
/// settings, on Windows: its buttons pressed, and the row made again to say what the registry has now. What it says and
/// its buttons are the row's own (a <see cref="UISetting"/> is made once), so the page is given the other one when the
/// registry changed, before it's built as the window opens and after a press. Never registers anything by itself.
/// </summary>
internal static class PhotosDefaultApp
{
    /// <summary>Whether Hex Photos is registered with Windows now. A test puts its own answer.</summary>
    internal static Func<bool> Registered = () => OperatingSystem.IsWindows() && HexPhotoTypes.IsRegistered;

    /// <summary>The row on the page made to say what the registry has, nothing done when it says so already.</summary>
    public static void Sync(SettingsPage page)
    {
        if (EditorSettingsCatalog.PhotosDefaultSwapped(page.Settings, Registered()) is { } rows)
            page.Settings = rows;
    }

    /// <summary>
    /// A button of the row pressed, by what the row showed when it was: Make Hex the photo viewer registers Hex Photos and
    /// opens Default apps on it, Default apps opens it, Remove takes the registration back. What went wrong is handed to
    /// <paramref name="problem"/> to be shown, never thrown.
    /// </summary>
    public static void Press(SettingsPage page, int which, Action<string> problem)
    {
        if (!OperatingSystem.IsWindows())
            return;

        bool shownRegistered = page.Settings.FirstOrDefault(row => row.Key == EditorSettingsCatalog.PHOTOS_DEFAULT) is { } row && EditorSettingsCatalog.ShowsRegistered(row);
        string? why = !shownRegistered ? HexPhotoTypes.Register() ?? HexPhotoTypes.OpenDefaultApps()
            : which == EditorSettingsCatalog.PHOTOS_UNREGISTER ? HexPhotoTypes.Unregister()
            : HexPhotoTypes.OpenDefaultApps();
        if (why is not null)
            problem(HexText.Get("settings_catalog.photos_default_app_failed", ("why", why)));
        Sync(page);
    }

    /// <summary>
    /// The Photos module switched: off, Hex Photos' registration is taken back so Windows doesn't offer a viewer that
    /// won't open. On, nothing, registering is only ever the person's own press.
    /// </summary>
    public static void ModuleSwitched(bool enabled)
    {
        if (OperatingSystem.IsWindows() && !enabled && HexPhotoTypes.IsRegistered && HexPhotoTypes.Unregister() is { } why)
            Console.WriteLine($"[Hex] Hex Photos stayed registered with Windows, {why}");
    }
}
