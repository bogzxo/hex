namespace Hex.Installation;

/// <summary>The editor context to carry across an in-app update.</summary>
public sealed record UpdateLaunch(string? WorkspaceFile = null, string? Folder = null, string? UserSid = null)
{
    public IReadOnlyList<string> EditorArguments()
    {
        List<string> args = ["--window", "--resume-update"];
        if (WorkspaceFile is not null) args.AddRange(["--workspace-file", WorkspaceFile]);
        if (Folder is not null) args.AddRange(["--folder", Folder]);
        return args;
    }
}
