using System.Diagnostics;

using Hex.Core.Photos;
using Hex.Shell;

namespace Hex.Dawn;

// A picture opened from the editor in Hex Photos, the viewer of its own (a picture in a tab stays the editor's way of
// showing one). The command palette's for the picture in the tab, the explorer's right click for the file under it, both
// while the Photos module is on. Hex.exe --photo starts it, or hands the picture to the Hex Photos that's running.
internal sealed class PhotosModuleContribution : IDawnModuleContribution
{
    public void Register(DawnModuleUi ui)
    {
        string title = ui.Text("photos_viewer.open_in");
        ui.Command("File/open", title, () =>
        {
            if (ui.ActiveDocumentPath is { } path)
                OpenInHexPhotos(path, ui.SayProblem);
        }, icon: "file-media", paletteOnly: true, visible: () => PhotoKinds.IsPhoto(ui.ActiveDocumentPath));

        ui.ExplorerItems((menu, target) =>
        {
            if (!target.IsFolder && PhotoKinds.IsPhoto(target.Path))
                menu.Add(title, () => OpenInHexPhotos(target.Path, ui.SayProblem), icon: "file-media");
        });

        if (!ui.IsSelfTest)
            ui.OnDisabled(static () => PhotosDefaultApp.ModuleSwitched(false));
    }

    /// <summary>Starts Hex.exe on a picture as Hex Photos. Said through <paramref name="say"/> when it can't.</summary>
    private static bool OpenInHexPhotos(string path, Action<string> say)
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
