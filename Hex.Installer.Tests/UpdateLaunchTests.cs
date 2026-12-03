using System.Diagnostics;
using Hex.Installation;
using Hex.Platform;

namespace Hex.Installer.Tests;

public sealed class UpdateLaunchTests
{
    [Fact]
    public void An_in_app_handoff_preserves_paths_and_requests_relaunch()
    {
        string root = Directory.CreateTempSubdirectory("hex-update-options-").FullName;
        try
        {
            File.WriteAllText(Path.Combine(root, InstallPaths.Manifest), """
                {"product":"bogzxo.Hex","schema":1,"version":"2.5.1","files":[]}
                """);
            string folder = Path.Combine(root, "Project with spaces");
            string workspace = Path.Combine(folder, "My workspace.hex-workspace");
            var args = InstallerHandoff.UpdateArguments(root, "v2.6.0", InstallChannel.Dev, new UpdateLaunch(workspace, folder));
            var options = SetupOptions.Parse([.. args, "--package", "release.zip"]);

            Assert.True(options.AutoRelaunch);
            Assert.Equal(root, options.Target);
            Assert.Equal(InstallChannel.Dev, options.Channel);
            Assert.Equal(Environment.ProcessId, options.Parent);
            using var current = Process.GetCurrentProcess();
            Assert.Equal(current.StartTime.ToUniversalTime().Ticks, options.ParentStart);
            var reopen = Assert.IsType<UpdateLaunch>(options.Reopen);
            Assert.Equal(workspace, reopen.WorkspaceFile);
            Assert.Equal(folder, reopen.Folder);
            if (OperatingSystem.IsWindows()) Assert.Equal(WindowsUpdateLaunch.CurrentUserSid(), reopen.UserSid);
            else Assert.Null(reopen.UserSid);
            Assert.Equal(new[] { "--window", "--resume-update", "--workspace-file", workspace, "--folder", folder }, reopen.EditorArguments());

            var legacy = SetupOptions.Parse(["--update", "--target", root, "--version", "v2.6.0", "--wait-pid", "123", "--wait-start", "42"]);
            Assert.True(legacy.AutoRelaunch);
            Assert.Equal(new[] { "--window", "--resume-update" }, legacy.Reopen!.EditorArguments());
            Assert.False(SetupOptions.Parse(["--target", root]).AutoRelaunch);
            Assert.False((options with { Preview = true }).AutoRelaunch);
        }
        finally { Directory.Delete(root, true); }
    }

    [Theory]
    [InlineData("--restart-workspace")]
    [InlineData("--restart-folder")]
    [InlineData("--restart-user")]
    public void Manual_setup_does_not_accept_restart_context(string option) =>
        Assert.Throws<ArgumentException>(() => SetupOptions.Parse([option, "value"]));

    [Fact]
    public void The_shell_token_command_line_preserves_spaces_quotes_and_trailing_backslashes()
    {
        const string executable = """C:\Program Files\Hex\Hex.exe""";
        string[] arguments = ["--window", "--folder", "D:\\My project\\", "", "say \"hello\"", "x\\\"y"];
        const string expected = "\"C:\\Program Files\\Hex\\Hex.exe\" --window --folder \"D:\\My project\\\\\" \"\" \"say \\\"hello\\\"\" \"x\\\\\\\"y\"";
        Assert.Equal(expected, WindowsUpdateLaunch.CommandLine(executable, arguments));
    }

    [Fact]
    public async Task The_update_pipe_addresses_the_exact_process_and_delivers_a_quit_request()
    {
        using var process = Process.GetCurrentProcess();
        long started = process.StartTime.ToUniversalTime().Ticks;
        var wake = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var listener = HexUpdateShutdown.Listen(() => wake.TrySetResult());
        try
        {
            Assert.False(await HexUpdateShutdown.AskToQuit(process.Id, started - 1, default));
            Assert.True(await HexUpdateShutdown.AskToQuit(process.Id, started, default));
            await wake.Task.WaitAsync(TimeSpan.FromSeconds(2));
            Assert.True(HexUpdateShutdown.TakeRequest());
            Assert.True(HexUpdateShutdown.Closing);
            Assert.False(HexUpdateShutdown.TakeRequest());
        }
        finally { HexUpdateShutdown.CancelClose(); }
    }
}
