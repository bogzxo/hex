namespace Hex.Core;

// Hex Photos' settings, the picture viewer that is a program of its own (Hex.Photos) and reads them out of the same
// settings.hor through Hex.Core, Dawn's settings window writing them. They're the person's own, a folder's .hex/settings.hor
// doesn't set them, and they mean nothing while module_photos is off (the window hides their rows then). Whether Hex Photos
// stays ready between pictures is no setting of its own, it goes with persistent_process.
internal sealed partial class HexSettings
{
    /// <summary>The ways a picture is first shown: fitted in the window, filling it, or a pixel of it a pixel of the screen.</summary>
    public static readonly string[] PhotosFits = ["fit", "fill", "actual"];

    /// <summary>What is behind a picture: a dark grey, black, or the theme's own background.</summary>
    public static readonly string[] PhotosStages = ["dark", "black", "theme"];

    /// <summary>The fewest and the most seconds a picture stays in a slideshow.</summary>
    public const float LEAST_SLIDESHOW_SECONDS = 1.0f, MOST_SLIDESHOW_SECONDS = 60.0f;

    /// <summary>
    /// How a picture is first shown, one of <see cref="PhotosFits"/>. A picture smaller than the window is never enlarged
    /// by fit.
    /// </summary>
    public string PhotosFit = "fit";

    /// <summary>What is behind the picture, one of <see cref="PhotosStages"/>.</summary>
    public string PhotosStage = "dark";

    /// <summary>Whether the strip of the folder's pictures runs along the bottom.</summary>
    public bool PhotosFilmstrip = true;

    /// <summary>Whether the information over the picture (its size, date, camera) shows as it opens.</summary>
    public bool PhotosInfo;

    /// <summary>How long a picture stays in a slideshow, in seconds, between <see cref="LEAST_SLIDESHOW_SECONDS"/> and <see cref="MOST_SLIDESHOW_SECONDS"/>.</summary>
    public float PhotosSlideshowSeconds = 4.0f;

    /// <summary>Whether a picture going to the recycle bin is asked about first.</summary>
    public bool PhotosConfirmDelete = true;

    /// <summary>Whether a picture zoomed past 100 % is scaled smoothly, nearest pixel when not (for pixel art).</summary>
    public bool PhotosSmooth = true;

    /// <summary>
    /// Whether a key is one of Hex Photos' settings, which the settings window and MCP read and set through their rows
    /// (<see cref="ValueOf"/>, <see cref="TryApply"/>) rather than a case of their own each.
    /// </summary>
    public static bool IsPhotosKey(string key) => Array.IndexOf(PhotosKeys, key) >= 0;

    private static readonly string[] PhotosKeys = [.. PhotosRows.Select(row => row.Key)];

    private static HexSettingRow[] PhotosRows =>
    [
        Choice("photos_fit", settings => settings.PhotosFit, (settings, value) => settings.PhotosFit = value, PhotosFits),
        Choice("photos_stage", settings => settings.PhotosStage, (settings, value) => settings.PhotosStage = value, PhotosStages),
        Flag("photos_filmstrip", settings => settings.PhotosFilmstrip, (settings, value) => settings.PhotosFilmstrip = value),
        Flag("photos_info", settings => settings.PhotosInfo, (settings, value) => settings.PhotosInfo = value),
        Number("photos_slideshow_seconds", settings => settings.PhotosSlideshowSeconds, (settings, value) => settings.PhotosSlideshowSeconds = value,
            LEAST_SLIDESHOW_SECONDS, MOST_SLIDESHOW_SECONDS),
        Flag("photos_confirm_delete", settings => settings.PhotosConfirmDelete, (settings, value) => settings.PhotosConfirmDelete = value),
        Flag("photos_smooth", settings => settings.PhotosSmooth, (settings, value) => settings.PhotosSmooth = value)
    ];
}
