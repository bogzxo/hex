namespace Hex.Shell;

internal static class HexAppId
{
    public static string ForMode(bool dusk, string buildSuffix = "") =>
        "bogzxo.Hex." + (dusk ? "Dusk" : "Dawn") + (buildSuffix.Length == 0 ? "" : "." + buildSuffix);
}
