using Hex.Installation;

namespace Hex.Installer;

internal sealed record SetupOptions(string Target, bool Uninstall, bool Update, string? Version, int? Parent, long ParentStart, bool Preview, string? Package = null,
    InstallChannel Channel = InstallChannel.Stable, bool TargetGiven = false, UpdateLaunch? Reopen = null)
{
    public bool AutoRelaunch => Update && !Preview;

    public static SetupOptions Parse(string[] args)
    {
        string? target = null;
        string? version = null;
        string? package = null;
        string? workspaceFile = null, folder = null, userSid = null;
        bool uninstall = false, update = false, preview = false;
        InstallChannel? channel = null;
        int? parent = null;
        long start = 0;
        for (int i = 0; i < args.Length; i++)
        {
            string Value() => ++i < args.Length ? args[i] : throw new ArgumentException(InstallText.Get("errors.argument_value"));
            switch (args[i])
            {
                case "--target": target = Path.GetFullPath(Value()); break;
                // Which Hex, stable or dev, the dev build going in a folder of its own beside the stable one
                case "--channel": channel = InstallChannels.Parse(Value()); break;
                case "--uninstall": uninstall = true; break;
                case "--update": update = true; break;
                case "--version": version = Value(); break;
                case "--package": package = Path.GetFullPath(Value()); break;
                case "--wait-pid": parent = int.Parse(Value()); break;
                case "--wait-start": start = long.Parse(Value()); break;
                case "--restart-workspace": workspaceFile = Path.GetFullPath(Value()); break;
                case "--restart-folder": folder = Path.GetFullPath(Value()); break;
                case "--restart-user": userSid = Value(); break;
                case "--preview": preview = true; break;
                default: throw new ArgumentException(InstallText.Get("errors.option", ("option", args[i])));
            }
        }
        if (uninstall && update || parent.HasValue && (parent <= 0 || start <= 0) || update && (parent is null || version is null)
            || !update && (package is not null || workspaceFile is not null || folder is not null || userSid is not null))
            throw new ArgumentException(InstallText.Get("errors.handoff"));
        // An installation said by its folder goes by the channel its record says, unless the command line said one
        bool given = target is not null;
        InstallChannel picked = channel ?? (given && File.Exists(Path.Combine(target!, InstallPaths.Manifest)) ? InstallChannels.Of(target!) : InstallChannel.Stable);
        target ??= InstallChannels.DefaultRoot(picked);
        if (target.Contains('\n') || target.Contains('\r') || target.Contains('"')) throw new ArgumentException(InstallText.Get("errors.destination"));
        if (update || uninstall) _ = InstallTransaction.ReadManifest(target);
        return new(target, uninstall, update, version, parent, start, preview, package, picked, given,
            update ? new UpdateLaunch(workspaceFile, folder, userSid) : null);
    }
}
