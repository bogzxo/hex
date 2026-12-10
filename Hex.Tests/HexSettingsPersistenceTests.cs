using System.Text;

using Hex.Core;

using Horizon.HIDL.Runtime;
using Horizon.Platform;
using Horizon.UI.Components;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public sealed class HexSettingsPersistenceTests : IDisposable
{
    private readonly string folder = Directory.CreateTempSubdirectory("hex-settings-save-").FullName;

    [Fact]
    public async Task A_short_lived_reader_does_not_lose_the_selected_look()
    {
        if (!OperatingSystem.IsWindows()) return;

        string path = Path.Combine(folder, "settings.hor");
        var settings = new HexSettings(path) { Theme = "aero", Material = "acrylic" };
        Assert.Null(settings.Save());

        using var held = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
        Assert.ThrowsAny<IOException>(() => DocumentFile.Write(path, "locked", new UTF8Encoding(false)));

        settings.Theme = "visual_studio";
        settings.Material = "solid";
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        Task<string?> save = Task.Run(() =>
        {
            started.SetResult();
            return settings.Save();
        });
        await started.Task;
        // Well inside the 185 ms the save goes on trying for (FileAccessRetry). At 60 a busy runner, whose delays run
        // long, let go of the file after the save had given up
        await Task.Delay(20);
        held.Dispose();

        Assert.Null(await save);
        var saved = new HexSettings(path);
        Assert.Equal(settings.Theme, saved.Theme);
        Assert.Equal(settings.Material, saved.Material);
    }

    [Fact]
    public async Task Concurrent_readers_see_complete_settings_while_looks_are_saved()
    {
        string path = Path.Combine(folder, "settings.hor");
        var settings = new HexSettings(path) { Theme = "aero", Material = "acrylic" };
        Assert.Null(settings.Save());

        // A reader that is already open can finish reading its version while the writer publishes another.
        using (Stream open = PlatformStorage.Current.OpenRead(path))
        {
            settings.Theme = "visual_studio";
            settings.Material = "solid";
            Assert.Null(settings.Save());
            using var previous = new StreamReader(open);
            Assert.Contains("theme: \"aero\"", await previous.ReadToEndAsync(), StringComparison.Ordinal);
        }

        var start = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        Task writer = Task.Run(async () =>
        {
            await start.Task;
            for (int i = 0; i < 32; i++)
            {
                settings.Theme = i % 2 == 0 ? "aero" : "visual_studio";
                settings.Material = i % 2 == 0 ? "acrylic" : "solid";
                Assert.Null(settings.Save());
            }
        });
        Task reader = Task.Run(async () =>
        {
            await start.Task;
            for (int i = 0; i < 128; i++)
            {
                var sections = SettingsSections.TryRead(path, out string? problem);
                Assert.Null(problem);
                var values = SettingsSections.Section(Assert.IsType<Dictionary<string, IRuntimeValue>>(sections), SettingsSections.EDITOR);
                string theme = Assert.IsType<StringValue>(values["theme"]).Value;
                Assert.True(theme is "aero" or "visual_studio");
                if (theme == "aero")
                    Assert.Equal("acrylic", Assert.IsType<StringValue>(values["material"]).Value);
                else
                    Assert.False(values.ContainsKey("material")); // Solid is the default.
                await Task.Yield();
            }
        });
        start.SetResult();
        await Task.WhenAll(writer, reader);
        Assert.Equal("visual_studio", new HexSettings(path).Theme);
    }

    [Fact]
    public void A_failed_workspace_write_keeps_the_latest_override_for_retry()
    {
        if (!OperatingSystem.IsWindows()) return;

        var settings = new HexSettings(null);
        Assert.Null(settings.LoadWorkspace(folder));
        Assert.Null(settings.SetWorkspace("tab_size", new NumberValue(2)));
        string path = HexSettings.WorkspacePathOf(folder);

        using (var held = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite))
        {
            Assert.NotNull(settings.SetWorkspace("tab_size", new NumberValue(4)));
            Assert.Null(settings.SetWorkspace("tab_size", new NumberValue(8)));
            Assert.True(settings.WorkspaceWritePending(path));
        }

        var (currentSaved, retry) = settings.RetryWorkspaceWrites(force: true);
        Assert.True(currentSaved);
        Assert.Null(retry);
        Assert.False(settings.WorkspaceWritePending(path));
        var reopened = new HexSettings(null);
        Assert.Null(reopened.LoadWorkspace(folder));
        Assert.Equal(8f, Assert.IsType<NumberValue>(reopened.WorkspaceValues["tab_size"]).Value);
    }

    public void Dispose() => Directory.Delete(folder, recursive: true);
}
