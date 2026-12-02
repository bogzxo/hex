using Hex.Core;
using Hex.Core.Modules;
using Hex.Shell;
using Horizon.HIDL;
using Horizon.HIDL.Runtime;
using Horizon.UI.Components;

namespace Hex.Tests;

/// <summary>Hex Photos' settings: what they start as, what the file may set them to, and that another process reads what Dawn wrote.</summary>
public sealed class HexSettingsPhotosTests : IDisposable
{
    private static readonly string[] Keys = [.. PhotosModule.Definition.Settings.Where(setting => setting is not ModuleSettingLink).Select(setting => setting.Key)];

    private readonly string root = Path.Combine(Path.GetTempPath(), "hex-photos-settings-" + Guid.NewGuid().ToString("N"));

    public void Dispose()
    {
        if (Directory.Exists(root))
            Directory.Delete(root, true);
    }

    private HexSettings UserSettings(params (string Key, IRuntimeValue Value)[] user)
    {
        Directory.CreateDirectory(root);
        string file = Path.Combine(root, "settings.hor");
        var editor = new HIDLObject();
        foreach (var (key, value) in user)
            editor.Add(key, value);
        File.WriteAllText(file, SettingsSections.Write(file, (SettingsSections.EDITOR, editor)));
        return new HexSettings(file);
    }

    [Fact]
    public void A_fresh_install_fits_photos_on_dark_with_the_filmstrip_and_no_information()
    {
        var settings = new HexSettings(null);
        Assert.True(settings.ModulePhotos);
        Assert.Equal("fit", settings.PhotosFit);
        Assert.Equal("theme", settings.PhotosStage);
        Assert.True(settings.PhotosFilmstrip);
        Assert.False(settings.PhotosInfo);
        Assert.Equal(4.0f, settings.PhotosSlideshowSeconds);
        Assert.True(settings.PhotosConfirmDelete);
        Assert.True(settings.PhotosSmooth);

        // The window's defaults are the same values
        foreach (string key in Keys)
            Assert.True(SettingValues.Same(settings.ValueOf(key), EditorSettingsCatalog.Usual[key]), key);
    }

    [Fact]
    public void The_file_sets_them_and_a_choice_it_doesnt_know_or_a_speed_out_of_range_is_held()
    {
        HexSettings settings = UserSettings(("photos_fit", new StringValue("actual")),
            ("photos_stage", new StringValue("black")), ("photos_info", Values.Bool(true)), ("photos_slideshow_seconds", new NumberValue(2.5f)),
            ("photos_smooth", Values.Bool(false)), ("module_photos", Values.Bool(false)));
        Assert.Equal("actual", settings.PhotosFit);
        Assert.Equal("black", settings.PhotosStage);
        Assert.True(settings.PhotosInfo);
        Assert.Equal(2.5f, settings.PhotosSlideshowSeconds);
        Assert.False(settings.PhotosSmooth);
        Assert.False(settings.ModulePhotos);

        HexSettings odd = UserSettings(("photos_fit", new StringValue("stretch")), ("photos_stage", new StringValue("purple")),
            ("photos_slideshow_seconds", new NumberValue(999.0f)));
        Assert.Equal("fit", odd.PhotosFit);
        Assert.Equal("theme", odd.PhotosStage);
        Assert.Equal(HexSettings.MOST_SLIDESHOW_SECONDS, odd.PhotosSlideshowSeconds);

        HexSettings quick = UserSettings(("photos_slideshow_seconds", new NumberValue(0.0f)));
        Assert.Equal(HexSettings.LEAST_SLIDESHOW_SECONDS, quick.PhotosSlideshowSeconds);
    }

    [Fact]
    public void What_Dawn_saves_another_process_reads_out_of_the_same_file()
    {
        HexSettings dawn = UserSettings();
        Assert.True(dawn.TryApply("photos_stage", new StringValue("black")));
        Assert.True(dawn.TryApply("photos_slideshow_seconds", new NumberValue(10.0f)));
        // A choice it doesn't know leaves the row as it was
        Assert.True(dawn.TryApply("photos_fit", new StringValue("nope")));
        dawn.PhotosFilmstrip = false;
        Assert.Null(dawn.Save());

        var photos = new HexSettings(Path.Combine(root, "settings.hor"));
        Assert.Equal("black", photos.PhotosStage);
        Assert.Equal(10.0f, photos.PhotosSlideshowSeconds);
        Assert.Equal("fit", photos.PhotosFit);
        Assert.False(photos.PhotosFilmstrip);
    }

    [Fact]
    public void They_are_the_persons_own_rows_of_Hex_Photos_section_and_hidden_with_the_module_off()
    {
        foreach (string key in Keys)
        {
            Assert.True(HexSettings.IsPhotosKey(key), key);
            Assert.False(HexSettings.IsWorkspaceKey(key), key);
            Assert.True(EditorSettingsCatalog.IsPhotosRow(key), key);
            Assert.Equal(EditorSettingsCatalog.PHOTOS, EditorSettingsCatalog.Settings.Single(setting => setting.Key == key).Group);
        }

        Assert.False(HexSettings.IsPhotosKey("module_photos"));
        Assert.Equal(HexSettings.PhotosFits, EditorSettingsCatalog.Settings.Single(setting => setting.Key == "photos_fit").Choices);
        Assert.Equal(HexSettings.PhotosStages, EditorSettingsCatalog.Settings.Single(setting => setting.Key == "photos_stage").Choices);
        Assert.Contains(EditorSettingsCatalog.Settings, setting => setting.Key == "module_photos" && setting.Group == EditorSettingsCatalog.MODULES);

        // Whether Hex Photos stays ready is the persistent process's: the first row of the section only sends there
        Assert.False(HexSettings.IsPhotosKey("photos_resident"));
        Assert.Null(new HexSettings(null).ValueOf("photos_resident"));
        var photos = EditorSettingsCatalog.Settings.Where(setting => setting.Group == EditorSettingsCatalog.PHOTOS).ToArray();
        Assert.Equal(EditorSettingsCatalog.PHOTOS_PERSISTENT, photos[0].Key);
        Assert.True(photos[0].ButtonsOnly);
        Assert.Single(photos[0].Buttons!);
        Assert.True(EditorSettingsCatalog.IsPhotosRow(photos[0].Key));
        Assert.False(HexSettings.IsPhotosKey(photos[0].Key));
        Assert.False(EditorSettingsCatalog.Usual.ContainsKey(photos[0].Key));
        Assert.Equal(EditorSettingsCatalog.STARTUP, EditorSettingsCatalog.Settings.Single(setting => setting.Key == "persistent_process").Group);
    }

    [Fact]
    public void The_default_photo_viewer_row_is_second_on_Windows_only_and_keeps_nothing()
    {
        var photos = EditorSettingsCatalog.Settings.Where(setting => setting.Group == EditorSettingsCatalog.PHOTOS).ToArray();
        if (!OperatingSystem.IsWindows())
        {
            Assert.DoesNotContain(photos, setting => setting.Key == EditorSettingsCatalog.PHOTOS_DEFAULT);
            return;
        }

        UISetting row = photos[1];
        Assert.Equal(EditorSettingsCatalog.PHOTOS_DEFAULT, row.Key);
        Assert.True(row.ButtonsOnly);
        Assert.True(EditorSettingsCatalog.IsPhotosRow(row.Key));
        Assert.False(HexSettings.IsPhotosKey(row.Key));
        Assert.False(EditorSettingsCatalog.Usual.ContainsKey(row.Key));
        Assert.Null(new HexSettings(null).ValueOf(row.Key));
        Assert.Contains("association", row.Keywords, StringComparison.Ordinal);

        // As it comes it's the row for Hex Photos not registered, the window swaps it as it opens when it is
        Assert.False(EditorSettingsCatalog.ShowsRegistered(row));
    }

    [Fact]
    public void The_default_photo_viewer_row_says_and_offers_what_the_registry_has()
    {
        UISetting not = EditorSettingsCatalog.PhotosDefaultRow(registered: false), registered = EditorSettingsCatalog.PhotosDefaultRow(registered: true);
        Assert.Equal(not.Key, registered.Key);
        Assert.Equal(not.Title, registered.Title);
        Assert.NotEqual(not.Help, registered.Help);
        Assert.Single(not.Buttons!);
        Assert.Equal(2, registered.Buttons!.Length);
        Assert.False(EditorSettingsCatalog.ShowsRegistered(not));
        Assert.True(EditorSettingsCatalog.ShowsRegistered(registered));
        Assert.True(not.ButtonsOnly && registered.ButtonsOnly);
        Assert.Equal(EditorSettingsCatalog.PHOTOS, registered.Group);

        // Swapped in its place when the registry says otherwise, nothing to do when it says the same or there's no row
        UISetting before = new("a", "A", Horizon.UI.Components.UIFormKind.Flag, string.Empty), after = new("b", "B", Horizon.UI.Components.UIFormKind.Flag, string.Empty);
        UISetting[] rows = [before, not, after];
        Assert.Null(EditorSettingsCatalog.PhotosDefaultSwapped(rows, registered: false));
        Assert.Null(EditorSettingsCatalog.PhotosDefaultSwapped([before, after], registered: true));
        UISetting[] swapped = EditorSettingsCatalog.PhotosDefaultSwapped(rows, registered: true)!;
        Assert.Equal(["a", EditorSettingsCatalog.PHOTOS_DEFAULT, "b"], swapped.Select(setting => setting.Key));
        Assert.True(EditorSettingsCatalog.ShowsRegistered(swapped[1]));
        Assert.Same(not, rows[1]);
        Assert.False(EditorSettingsCatalog.ShowsRegistered(EditorSettingsCatalog.PhotosDefaultSwapped(swapped, registered: false)![1]));
    }
}
