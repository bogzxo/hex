using Hex.Shell;

using Horizon.Platform;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private void TestWindowsShell(HexPointerScript test)
    {
        // This suite calls the real shell. Ordinary editor self-tests leave its per-user state alone.
        if (!OperatingSystem.IsWindows() || !HexIdentity.TryGetWindowsShellTestId(out _))
            return;

        string? report = Environment.GetEnvironmentVariable("HORIZON_PLATFORM_REPORT");
        bool Reported(string key, string value)
        {
            if (report is null)
                return true;
            try
            {
                using var file = new FileStream(report, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                using var reader = new StreamReader(file);
                while (reader.ReadLine() is { } line)
                {
                    if (line == $"{key}={value}")
                        return true;
                }
                return false;
            }
            catch (IOException)
            {
                return false;
            }
        }

        test.WaitFor(() => PlatformAttention.Current is not null && Reported("shell.taskbar", "ready"), 8);
        test.Check("win-shell: Windows created the taskbar button", () => PlatformAttention.Current is not null && Reported("shell.taskbar", "ready"));
        test.Run(() =>
        {
            PlatformAttention.Current?.SetLaunchItems([
                // User tasks remain available when Windows hides recent items.
                new PlatformLaunchItem("New Test Window", "--window --fresh"),
                new PlatformLaunchItem("New Test Scratchpad", $"--window --fresh {WindowsTaskbar.ScratchpadArgument}"),
            ]);
            PlatformAttention.Current?.SetBadge("2");
            PlatformAttention.Current?.SetProgress(AttentionProgress.Indeterminate);
        });
        test.WaitFor(() => Reported("shell.progress.state", "indeterminate")
            && Reported("shell.badge.label", "2") && Reported("shell.jumplist.items", "2"), 8);
        CheckProgress("indeterminate");
        test.Check("win-shell: overlay badge was set", () => Reported("shell.badge.hr", "0x0") && Reported("shell.badge.label", "2"));
        test.Check("win-shell: two jump list entries committed", () =>
            Reported("shell.jumplist.hr", "0x0") && Reported("shell.jumplist.items", "2"));
        test.Settle(0.6f);

        test.Run(() => PlatformAttention.Current?.SetProgress(AttentionProgress.Normal, 0.65));
        CheckProgress("normal");
        test.Check("win-shell: determinate progress is 65 percent", () => Reported("shell.progress.completed", "6500"));
        test.Settle(2.0f);

        test.Run(() => PlatformAttention.Current?.SetProgress(AttentionProgress.Paused, 1));
        CheckProgress("paused");
        test.Settle(0.7f);

        test.Run(() => PlatformAttention.Current?.SetProgress(AttentionProgress.Error, 1));
        CheckProgress("error");
        test.Settle(0.7f);
        test.Run(() => PlatformNotifications.Post(new PlatformNotificationRequest(
            "w3-shell-test", "Hex Windows Shell Test", "Task finished", "Test notification from the scratch build.",
            PrimaryActionTitle: "Open", SecondaryActionTitle: "Dismiss", Group: "w3-tests", Sound: false)));
        test.WaitFor(() => Reported("shell.toast.tag", "w3-shell-test"), 4);
        test.Check("win-shell: Windows permits notifications", () =>
            PlatformNotifications.Permission == NotificationPermission.Granted && Reported("shell.toast.setting", "enabled"));
        test.Check("win-shell: Windows accepted the test toast", () =>
            Reported("shell.toast.hr", "0x0") && Reported("shell.toast.tag", "w3-shell-test"));
        test.Settle(2.0f);

        test.Run(() =>
        {
            PlatformAttention.Current?.SetBadge(null);
            PlatformAttention.Current?.SetProgress(AttentionProgress.None);
        });
        CheckProgress("none");
        test.Check("win-shell: overlay badge cleared", () => Reported("shell.badge.hr", "0x0") && Reported("shell.badge.label", ""));

        void CheckProgress(string state)
        {
            test.WaitFor(() => Reported("shell.progress.state", state), 2);
            test.Check($"win-shell: {state} progress applied", () =>
                Reported("shell.progress.hr", "0x0") && Reported("shell.progress.state", state));
        }
    }
}
