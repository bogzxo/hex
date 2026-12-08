using System.Numerics;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;

using Hex.Core;

using Horizon.Core.Platform;
using Horizon.Core.Threading;
using Horizon.Platform;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

namespace Hex.Shell;

/// <summary>
/// Which theme the editor is drawn in while it follows the system's light or dark appearance. A pure
/// decision: what the person picked stays what they picked, this only says what is shown. Only the flat skin has the
/// pairs, any other skin is shown as it is.
/// </summary>
internal static partial class HexAppearance
{
    /// <summary>The themes of the flat skin that are on paper. Every other theme of it is dark.</summary>
    private static readonly HashSet<string> Light = new(StringComparer.Ordinal) { "light", "solstice_day" };

    internal static bool IsAcrylicTheme(string? theme) => theme is "acrylic" or "acrylic_light";

    /// <summary>
    /// The theme to draw the editor in. The person's own while they don't follow the system, in a skin without the pairs, or
    /// when it is the system's mode already. Otherwise its other half: Solstice and Graphite go to Solstice Day (and Solstice
    /// Day back to Solstice), the rest of the flat skin's dark themes to Light (and Light back to Dark).
    /// </summary>
    public static string ThemeFor(bool followSystem, bool? isDark, string skin, string userTheme)
    {
        if (!followSystem || isDark is not bool dark || !string.Equals(skin, "flat", StringComparison.Ordinal) || userTheme.Length == 0)
            return userTheme;

        if (IsAcrylicTheme(userTheme))
            return dark ? "acrylic" : "acrylic_light";

        if (userTheme == HexAeroColors.Theme)
            return userTheme;

        bool userIsLight = Light.Contains(userTheme);
        if (userIsLight != dark)
            return userTheme;

        if (dark)
            return userTheme == "solstice_day" ? "solstice" : "dark";

        return userTheme is "solstice" or "graphite" ? "solstice_day" : "light";
    }

    internal readonly record struct ThemeFamily(string Key, string Title);

    public static IReadOnlyList<ThemeFamily> Families { get; } =
    [
        new("solstice", "Solstice"),
        new("graphite", "Graphite"),
        new("fluent", "Fluent"),
        new("classic", "Classic"),
        new("horizon", "Horizon"),
        new("midnight", "Midnight"),
        new("slate", "Slate"),
        new("sunset", "Sunset"),
        new("visual_studio", "Visual Studio"),
        new(HexAeroColors.Theme, HexAeroColors.Name)
    ];

    private static HexSettings? activeSettings;
    private static SimulationContext? terminalContext;
    private static string? appliedTerminalPalette;
    private static int terminalUpdatePending;

    // Hex.Settings is also used for offline tests and previews. Bind only the running application's settings.
#pragma warning disable CA2255
    [ModuleInitializer]
    internal static void ObserveTerminalAppearance()
    {
        HexSettings.AppearanceLoaded += TrackSettings;
        HexSettings.ThemeChanged += settings =>
        {
            if (ReferenceEquals(settings, Volatile.Read(ref activeSettings)))
                QueueTerminalPalette();
        };
        PlatformAppearance.Changed += QueueTerminalPalette;
    }
#pragma warning restore CA2255

    private static void TrackSettings(HexSettings settings, bool primary)
    {
        if (!primary && !(Volatile.Read(ref activeSettings)?.FilePath is { } path &&
            settings.FilePath is { } other && PlatformPaths.Same(path, other)))
            return;

        Volatile.Write(ref activeSettings, settings);
        if (SynchronizationContext.Current is SimulationContext context)
            Volatile.Write(ref terminalContext, context);

        TerminalSettings.MatchTheme ??= MatchedTerminalPalette;
        QueueTerminalPalette();
    }

    private static string? MatchedTerminalPalette()
    {
        if (Volatile.Read(ref activeSettings) is not { } settings)
            return null;

        bool? dark = PlatformAppearance.IsSupported ? PlatformAppearance.IsDark : null;
        return HexAppearanceState.Resolve(settings, new HexAppearanceEnvironment(SystemDark: dark)).TerminalTheme;
    }

    private static void QueueTerminalPalette()
    {
        if (Volatile.Read(ref terminalContext) is not { } context || Interlocked.Exchange(ref terminalUpdatePending, 1) != 0)
            return;

        context.Post(static _ =>
        {
            Volatile.Write(ref terminalUpdatePending, 0);
            string? palette = MatchedTerminalPalette();
            if (palette == appliedTerminalPalette)
                return;

            appliedTerminalPalette = palette;
            TerminalSettings.MatchThemeChanged();
        }, null);
    }

    internal static PlatformFrameAppearance FrameFor(bool dark, Vector4 surface, Vector4 border, bool highContrast)
    {
        if (highContrast || border.W <= 0)
            return new(dark, null);

        // DWM takes an opaque COLORREF. Preserve the thin border's tone against the Hex surface.
        Vector4 edge = Vector4.Lerp(surface, border, Math.Clamp(border.W, 0f, 1f));
        return new(dark, (edge.X, edge.Y, edge.Z));
    }

    internal readonly record struct ContrastColors(Vector4 Background, Vector4 Text, Vector4 Highlight, Vector4 Link, Vector4 Disabled)
    {
        internal void Apply(UIPalette palette)
        {
            palette.Text = palette.ControlText = palette.IconLabel = palette.BarText = palette.DimText = Text;
            palette.Field = palette.Panel = palette.Control = palette.Track = Background;
            palette.Accent = palette.Highlight = Highlight;
            palette.Border = Text;
            palette.Link = Link;
            palette.DisabledTint = Disabled;
            palette.Hover = Highlight with { W = 0.18f };
            palette.Selection = Highlight with { W = 0.30f };
            palette.TextShadow = Vector4.Zero;
            palette.Derive(new Dictionary<string, Vector4>
            {
                ["link_color"] = Link,
                ["selection_color"] = palette.Selection,
                ["dim_text_color"] = Text
            }, syntaxGiven: false);
        }
    }

    [SupportedOSPlatform("windows")]
    internal static ContrastColors ReadContrastColors()
    {
        const int COLOR_WINDOW = 5, COLOR_WINDOWTEXT = 8, COLOR_HIGHLIGHT = 13, COLOR_GRAYTEXT = 17, COLOR_HOTLIGHT = 26;
        return new(SystemColor(COLOR_WINDOW), SystemColor(COLOR_WINDOWTEXT), SystemColor(COLOR_HIGHLIGHT),
            SystemColor(COLOR_HOTLIGHT), SystemColor(COLOR_GRAYTEXT));
    }

    [SupportedOSPlatform("windows")]
    private static Vector4 SystemColor(int index)
    {
        uint color = GetSysColor(index);
        return new((color & 0xFF) / 255f, ((color >> 8) & 0xFF) / 255f, ((color >> 16) & 0xFF) / 255f, 1f);
    }

    [LibraryImport("user32.dll")]
    private static partial uint GetSysColor(int index);
}
