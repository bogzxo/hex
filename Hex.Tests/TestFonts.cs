using Horizon.UI;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Tests;

internal static class TestFonts
{
    public static readonly UIFont CascadiaMono = new(
        Path.Combine(AppContext.BaseDirectory, "Assets", "fonts", "cascadia_mono"),
        "cascadia_mono.ttf");
}
