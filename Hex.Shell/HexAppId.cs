using Hex.Platform;

namespace Hex.Shell;

internal static class HexAppId
{
    public static string ForMode(bool dusk, string buildSuffix = "") =>
        (dusk ? HexAppIdentity.Dusk : HexAppIdentity.Dawn).AppIdFor(buildSuffix);
}
