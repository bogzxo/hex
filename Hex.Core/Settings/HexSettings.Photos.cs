using Hex.Core.Modules;

namespace Hex.Core;

// The viewer is a program of its own. Dawn and Dusk write its user settings to the file it reads.
internal sealed partial class HexSettings
{
    public static readonly string[] PhotosFits = [.. PhotosModule.Fit.Choices];
    public static readonly string[] PhotosStages = [.. PhotosModule.Stage.Choices];

    public const float LEAST_SLIDESHOW_SECONDS = PhotosModule.LeastSlideshowSeconds,
        MOST_SLIDESHOW_SECONDS = PhotosModule.MostSlideshowSeconds;

    /// <summary>How a picture is first shown. Fit never enlarges a picture smaller than its window.</summary>
    public string PhotosFit { get => Get(PhotosModule.Fit); set => Set(PhotosModule.Fit, value); }

    public string PhotosStage { get => Get(PhotosModule.Stage); set => Set(PhotosModule.Stage, value); }
    public bool PhotosFilmstrip { get => Get(PhotosModule.Filmstrip); set => Set(PhotosModule.Filmstrip, value); }
    public bool PhotosInfo { get => Get(PhotosModule.Info); set => Set(PhotosModule.Info, value); }
    public float PhotosSlideshowSeconds { get => Get(PhotosModule.SlideshowSeconds); set => Set(PhotosModule.SlideshowSeconds, value); }
    public bool PhotosConfirmDelete { get => Get(PhotosModule.ConfirmDelete); set => Set(PhotosModule.ConfirmDelete, value); }
    public bool PhotosSmooth { get => Get(PhotosModule.Smooth); set => Set(PhotosModule.Smooth, value); }

    public static bool IsPhotosKey(string key) => PhotosModule.Definition.Settings.Any(setting =>
        setting is not ModuleSettingLink && setting.Key == key);
}
