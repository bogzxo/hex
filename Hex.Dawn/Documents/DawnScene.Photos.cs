using System.Diagnostics;

using Hex.Core.Modules;
using Hex.Core.Photos;

namespace Hex.Dawn;

// A picture opened from the editor in Hex Photos, the viewer of its own (a picture in a tab stays the editor's way of
// showing one). The command palette's for the picture in the tab, the explorer's right click for the file under it, both
// while the Photos module is on. Hex.exe --photo starts it, or hands the picture to the Hex Photos that's running.
internal sealed partial class DawnScene
{
    private void AddPhotosCommands()
    {
        var open = commands.Add("File/open", Said("photos_viewer.open_in"), () =>
        {
            if (document.Path is { } path)
                OpenInHexPhotos(path);
        }, icon: "file-media");
        open.PaletteOnly = true;
        open.IsVisible = () => HexModules.IsEnabled(HexModuleId.Photos) && PhotoKinds.IsPhoto(document.Path);
    }

    /// <summary>A picture in Hex Photos, false with what was said when it couldn't be.</summary>
    internal bool OpenInHexPhotos(string path) => OpenInHexPhotos(path, message => Say(message, error: true));

    /// <summary>Starts Hex.exe on a picture as Hex Photos. Said through <paramref name="say"/> when it can't.</summary>
    internal static bool OpenInHexPhotos(string path, Action<string> say)
    {
        if (HexHost.NoProcesses("Hex Photos") is { } why)
        {
            say(why);
            return false;
        }
        if (System.Environment.ProcessPath is not { } exe)
            return false;

        try
        {
            var start = new ProcessStartInfo(exe) { UseShellExecute = false };
            start.ArgumentList.Add(PhotoLaunch.ARGUMENT);
            start.ArgumentList.Add(Path.GetFullPath(path));
            Process.Start(start)?.Dispose();
            return true;
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException or IOException)
        {
            say(HexText.Get("photos_viewer.not_opened", ("name", Path.GetFileName(path)), ("problem", e.Message)));
            return false;
        }
    }
}
