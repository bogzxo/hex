namespace Hex.Platform;

/// <summary>File association values shared by the desktop settings and installer.</summary>
public static class HexAssociationSpecs
{
    public static string EditorProgId(bool dev) => "bogzxo.Hex.File" + (dev ? ".Dev" : "");
    public static string EditorName(bool dev) => dev ? "Hex Dev" : "Hex";

    public static HexAssociationSpec Editor(string exe, bool dev) =>
        Editor(exe, EditorProgId(dev), EditorName(dev), !dev);

    public static HexAssociationSpec Editor(string exe, string progId, string name, bool applicationEntry) =>
        new(exe, progId, name, EditorCommand(exe), name + " document", name + " code editor",
            @"Software\Classes\" + progId + @"\Capabilities", "HexOpenWithKeys",
            "Another Hex installation owns this file type registration.")
        {
            GuardRegisteredApplication = true,
            ScanLegacyExtensionsOnRemove = true,
            RegisterApplicationExecutable = applicationEntry
        };

    public static string PhotosProgId(bool dev) => "bogzxo.Hex.Photo" + (dev ? ".Dev" : "");
    public static string PhotosName(bool dev) => dev ? "Hex Photos Dev" : "Hex Photos";

    public static HexAssociationSpec Photos(string exe, bool dev)
    {
        string name = PhotosName(dev);
        string root = @"Software\bogzxo\" + name;
        return new HexAssociationSpec(exe, PhotosProgId(dev), name, $"\"{exe}\" --photo \"%1\"",
            name + " picture", "Hex Photos, the picture viewer of Hex", root + @"\Capabilities",
            "HexPhotoKeys", "Another Hex installation owns the Hex Photos registration.")
        {
            OwnedCapabilitiesRoot = root,
            FriendlyTypeName = true,
            CapabilitiesIcon = true
        };
    }

    internal static string EditorCommand(string exe) => $"\"{exe}\" \"%1\"";
}
