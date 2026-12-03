namespace Hex.Core.Modules;

/// <summary>The optional Hex Photos viewer and its user settings.</summary>
public static class PhotosModule
{
    public const string Id = "photos";
    public const string Section = "Hex · Photos";
    public const string PersistentKey = "photos_persistent";
    public const float LeastSlideshowSeconds = 1.0f, MostSlideshowSeconds = 60.0f;

    public static readonly ModuleSettingLink Persistent = new(PersistentKey, Section, "persistent_process", "settings_catalog.photos_persistent_button");
    public static readonly ModuleChoice Fit = new("photos_fit", "fit", Section, Array.AsReadOnly(new[] { "fit", "fill", "actual" }));
    // "theme" is the window's own material round the picture (its glass, Acrylic or Mica with Dawn's tint), the others opaque
    public static readonly ModuleChoice Stage = new("photos_stage", "theme", Section, Array.AsReadOnly(new[] { "dark", "black", "theme" }));
    public static readonly ModuleFlag Filmstrip = new("photos_filmstrip", true, Section);
    public static readonly ModuleFlag Info = new("photos_info", false, Section);
    public static readonly ModuleNumber SlideshowSeconds = new("photos_slideshow_seconds", 4.0f, Section,
        LeastSlideshowSeconds, MostSlideshowSeconds, Step: 0.5f, Slider: true, Unit: "s");
    public static readonly ModuleFlag ConfirmDelete = new("photos_confirm_delete", true, Section);
    public static readonly ModuleFlag Smooth = new("photos_smooth", true, Section);

    public static HexModule Definition { get; } = new(Id, restartRequired: false,
        settings: [Persistent, Fit, Stage, Filmstrip, Info, SlideshowSeconds, ConfirmDelete, Smooth]);
}
