using Horizon.Core.Threading;

namespace Hex.Dawn;

internal sealed partial class HexDebugging
{
    /// <summary>Where netcoredbg is, null when it's nowhere.</summary>
    internal string? Netcoredbg()
    {
        string exe = OperatingSystem.IsWindows() ? "netcoredbg.exe" : "netcoredbg";
        if (context.Settings.Values.DebuggerPath.Length > 0 && File.Exists(context.Settings.Values.DebuggerPath))
            return context.Settings.Values.DebuggerPath;

        foreach (string folder in new[] { Hex.Core.HexHost.ProgramFolder, TerminalFiles.UserFolder })
        {
            string there = Path.Combine(folder, "netcoredbg", exe);
            if (File.Exists(there))
                return there;
        }

        // Started from the Dock or a launcher, the PATH a terminal has (ProcessEnvironment.ImportLoginShell)
        Horizon.Core.Processes.ProcessEnvironment.WaitForLoginShell();
        foreach (string folder in Horizon.Core.Processes.ProcessEnvironment.Path().Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries))
        {
            string there = Path.Combine(folder.Trim('"'), exe);
            if (File.Exists(there))
                return there;
        }

        return null;
    }

    // What to say when there's no netcoredbg, where to get one for this machine. Its releases (github.com/Samsung/netcoredbg)
    // have Windows, Linux (x64 and arm64) and Intel Macs, an Apple silicon Mac builds it from its source
    private string NoDebugger =>
        OperatingSystem.IsMacOS() && System.Runtime.InteropServices.RuntimeInformation.ProcessArchitecture == System.Runtime.InteropServices.Architecture.Arm64
            ? context.Strings.Said("debugging.no_debugger_apple")
            : context.Strings.Said("debugging.no_debugger", ("exe", OperatingSystem.IsWindows() ? "Hex.exe" : "Hex"));

    // Whether it was said that C# runs without the debugger, said the first time only
    private bool saidNoDebugger;

    /// <summary>
    /// F5 on C# without netcoredbg, it runs without being debugged, which is said the first time on a card that installs
    /// it where Hex looks for it.
    /// </summary>
    internal void SayRunWithoutDebugger()
    {
        if (saidNoDebugger)
            return;

        saidNoDebugger = true;
        context.Notices.Note(context.Strings.Said("debugging.running_without", ("why", NoDebugger)));
        if (NetcoredbgAsset() is not null)
            context.Notices.Notify(context.Strings.Said("debugging.running_without_card"), false, (context.Strings.Said("debugging.install_netcoredbg"), InstallNetcoredbg));
    }

    private const string NETCOREDBG_REPO = "Samsung/netcoredbg";

    /// <summary>
    /// The file of netcoredbg's releases for this machine, null for one it has none for (an Apple silicon Mac builds it
    /// from its source).
    /// </summary>
    internal static string? NetcoredbgAsset()
    {
        bool arm = System.Runtime.InteropServices.RuntimeInformation.ProcessArchitecture == System.Runtime.InteropServices.Architecture.Arm64;
        if (OperatingSystem.IsWindows())
            return arm ? null : "netcoredbg-win64.zip";
        if (OperatingSystem.IsLinux())
            return arm ? "netcoredbg-linux-arm64.tar.gz" : "netcoredbg-linux-amd64.tar.gz";
        if (OperatingSystem.IsMacOS())
            return arm ? null : "netcoredbg-osx-amd64.tar.gz";
        return null;
    }

    // Whether an install F5 started by itself didn't go, after which F5 runs C# without the debugger rather than trying again
    private bool installFailed;

    /// <summary>
    /// F5 on C# with no netcoredbg anywhere, it's installed first with its card up and then F5 goes on into the debug
    /// session, the way Visual Studio has its debugger there from the start. It said C# ran without the debugger and
    /// left the install to a button. True while that's what happens, false when it can't be (no release for this machine,
    /// the self test, or an install that didn't go), and F5 runs the program without it then.
    /// </summary>
    internal bool InstallingFirst(Action then)
    {
        if (!InstallsItself || installFailed || NetcoredbgAsset() is null || Netcoredbg() is not null)
            return false;

        // F5 again while it installs has it go on once, from where the first F5 was
        if (context.Work.Find("netcoredbg") is { } going)
        {
            context.Work.Renew(going);
            context.Notices.Say(context.Strings.Said("debugging.still_installing"));
            return true;
        }

        context.Notices.Say(context.Strings.Said("debugging.installing_first"));
        InstallNetcoredbg(installed =>
        {
            installFailed |= !installed;
            then();
        });
        return true;
    }

    /// <summary>
    /// netcoredbg downloaded from its newest release and unpacked into Hex's own folder of things (where it's looked for
    /// first), on a card while it goes. It said where to get it and left the rest to whoever read that.
    /// </summary>
    internal void InstallNetcoredbg() => InstallNetcoredbg(null);

    /// <summary>The same, and whether it's there now said to whoever asked once it's done.</summary>
    private void InstallNetcoredbg(Action<bool>? done)
    {
        if (NetcoredbgAsset() is not { } asset)
        {
            context.Windows.OpenInBrowser($"https://github.com/{NETCOREDBG_REPO}/releases");
            done?.Invoke(false);
            return;
        }

        string into = TerminalFiles.UserFolder;
        context.Work.Start("netcoredbg", context.Strings.Said("debugging.installing_netcoredbg"), async work =>
        {
            // Straight from the newest release's file, GitHub's API allows sixty questions an hour and Hex's version checks
            // had used them, the download doesn't ask it anything
            string url = $"https://github.com/{NETCOREDBG_REPO}/releases/latest/download/{asset}";

            string download = Path.Combine(Path.GetTempPath(), asset);
            await HexReleases.Download(url, download, progress => work.Report(progress, context.Strings.Said("debugging.downloading", ("asset", asset))), work.Token).ConfigureAwait(false);
            work.Say(context.Strings.Said("debugging.unpacking"));
            Unpack(download, into);
            File.Delete(download);
        }, item =>
        {
            string? there = item.State == WorkState.Succeeded ? Netcoredbg() : null;
            if (there is not null)
                context.Notices.Say(context.Strings.Said("debugging.netcoredbg_installed", ("path", there)));
            else
                foreach (string said in item.Output)
                    context.Notices.Note(said, error: true);
            done?.Invoke(there is not null);
        });
    }

    /// <summary>A zip or a .tar.gz unpacked into a folder, what's there written over.</summary>
    internal static void Unpack(string archive, string into)
    {
        Directory.CreateDirectory(into);
        if (archive.EndsWith(".zip", StringComparison.OrdinalIgnoreCase))
        {
            System.IO.Compression.ZipFile.ExtractToDirectory(archive, into, overwriteFiles: true);
            return;
        }

        using FileStream file = File.OpenRead(archive);
        using var unzipped = new System.IO.Compression.GZipStream(file, System.IO.Compression.CompressionMode.Decompress);
        System.Formats.Tar.TarFile.ExtractToDirectory(unzipped, into, overwriteFiles: true);
    }
}
