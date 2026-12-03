namespace Hex.Platform;

/// <summary>The identity a Hex app face presents to Windows and to desktop window managers.</summary>
public sealed record HexAppIdentity(string AppId, string WindowId, string ShellName)
{
    public static HexAppIdentity Dawn { get; } = new("bogzxo.Hex.Dawn", "hex-dawn", "Hex");
    public static HexAppIdentity Dusk { get; } = new("bogzxo.Hex.Dusk", "hex-dusk", "Hex Dusk");
    public static HexAppIdentity Photos { get; } = new("bogzxo.Hex.Photos", "hex-photos", "Hex Photos");

    public string AppIdFor(string buildSuffix) =>
        buildSuffix.Length == 0 ? AppId : AppId + "." + buildSuffix;

    public string WindowIdFor(string buildSuffix) =>
        buildSuffix.Length == 0 ? WindowId : WindowId + "-" + buildSuffix.ToLowerInvariant();
}
