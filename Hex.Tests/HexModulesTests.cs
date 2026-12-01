using Hex.Core;
using Hex.Core.Modules;
using Hex.Dawn;
using Hex.Shell;
using Horizon.HIDL.Runtime;

namespace Hex.Tests;

[CollectionDefinition("HexModules", DisableParallelization = true)]
public sealed class HexModulesCollection;

[Collection("HexModules")]
public sealed class HexModulesTests : IDisposable
{
    public HexModulesTests() => HexModules.ResetForTests();

    public void Dispose() => HexModules.ResetForTests();

    [Fact]
    public void Catalog_exposes_all_first_party_modules_and_supports_registration()
    {
        string[] expected = [HexModuleId.Link, HexModuleId.LocalAi, HexModuleId.Agentic, HexModuleId.Notebooks, HexModuleId.Designer, HexModuleId.Photos];
        foreach (string id in expected)
        {
            HexModuleDescriptor? descriptor = HexModuleCatalog.Find(id);
            Assert.NotNull(descriptor);
            Assert.Equal($"module_{id}", descriptor.SettingKey);
            Assert.True(descriptor.DefaultEnabled);
        }

        HexModuleDescriptor notebooks = HexModuleCatalog.Find("NOTEBOOKS")!;
        Assert.Equal("Hex.Notebooks.Render", notebooks.NativeLibrary);
        Assert.Contains("Hex.Notebooks.Render", notebooks.OwnedNativeFiles);
        Assert.True(HexModuleCatalog.Find(HexModuleId.Agentic)!.RestartRequired);
        // Every module built into Dawn at start changes on a restart, only Photos follows its switch at once
        foreach (string id in new[] { HexModuleId.Link, HexModuleId.LocalAi, HexModuleId.Notebooks, HexModuleId.Designer })
            Assert.True(HexModuleCatalog.Find(id)!.RestartRequired, id);

        // Hex Photos is a program of its own, no native library to leave out and nothing to restart
        HexModuleDescriptor photos = HexModuleCatalog.Find(HexModuleId.Photos)!;
        Assert.Equal(("modules.photos_title", "modules.photos_help"), (photos.TitleKey, photos.HelpKey));
        Assert.False(photos.RestartRequired);
        Assert.Null(photos.NativeLibrary);
        Assert.Equal(HexModuleId.Photos, HexModuleCatalog.All[^1].Id);
    }

    [Fact]
    public void Runtime_gating_respects_cli_forced_off_overrides()
    {
        Assert.True(HexModules.IsEnabled(HexModuleId.Link));
        Assert.True(HexModules.IsEnabled(HexModuleId.Notebooks));

        HexModules.SetEnabled(HexModuleId.Designer, false);
        Assert.False(HexModules.IsEnabled(HexModuleId.Designer));
        HexModules.SetEnabled(HexModuleId.Designer, true);
        Assert.True(HexModules.IsEnabled(HexModuleId.Designer));

        HexModules.ApplyArguments(["--no-module", "link", "--no-module=notebooks,local_ai"]);
        Assert.False(HexModules.IsEnabled(HexModuleId.Link));
        Assert.False(HexModules.IsEnabled(HexModuleId.Notebooks));
        Assert.False(HexModules.IsEnabled(HexModuleId.LocalAi));
        Assert.True(HexModules.IsEnabled(HexModuleId.Agentic));

        // CLI overrides always beat settings toggles
        HexModules.SetEnabled(HexModuleId.Link, true);
        Assert.False(HexModules.IsEnabled(HexModuleId.Link));
    }

    [Fact]
    public void Hex_part_follows_the_editor_with_modules_photos_startup_windows_and_discord()
    {
        Assert.Equal(["Editor", "Hex", "Terminal", "Appearance", "Performance", "AI", "Link", "Extensions"], EditorSettingsCatalog.Parts);
        string[] hex = [.. EditorSettingsCatalog.Sections.Where(section => section.StartsWith("Hex · ", StringComparison.Ordinal))];
        Assert.Equal([EditorSettingsCatalog.MODULES, EditorSettingsCatalog.PHOTOS, EditorSettingsCatalog.STARTUP, WindowsSource.GROUP, EditorSettingsCatalog.DISCORD], hex);
        Assert.Equal(Array.IndexOf(EditorSettingsCatalog.Sections, EditorSettingsCatalog.DESIGNER) + 1, Array.IndexOf(EditorSettingsCatalog.Sections, EditorSettingsCatalog.MODULES));

        // Photos holds Hex Photos' rows and only those
        Assert.All(EditorSettingsCatalog.Settings.Where(row => row.Group == EditorSettingsCatalog.PHOTOS), row => Assert.True(EditorSettingsCatalog.IsPhotosRow(row.Key)));

        // The rows that moved out of the editor keep their keys and are still found by its name
        foreach (string key in new[] { "module_link", "module_designer", "reopen_last", "persistent_process", "persistent_at_login", HexSettings.DISCORD_PRESENCE, "discord_hide_globs" })
        {
            var row = EditorSettingsCatalog.Settings.Single(setting => setting.Key == key);
            Assert.StartsWith("Hex · ", row.Group, StringComparison.Ordinal);
            Assert.Contains("editor", row.Keywords, StringComparison.OrdinalIgnoreCase);
        }
        Assert.All(new[] { "reopen_last", "persistent_process", "persistent_at_login" },
            key => Assert.Equal(EditorSettingsCatalog.STARTUP, EditorSettingsCatalog.Settings.Single(setting => setting.Key == key).Group));
    }

    [Fact]
    public void Settings_round_trip_module_flags_as_user_only_and_sync_to_runtime()
    {
        string[] keys = ["module_link", "module_local_ai", "module_agentic", "module_notebooks", "module_designer", "module_photos"];
        foreach (string key in keys)
        {
            Assert.False(HexSettings.IsWorkspaceKey(key));
            Assert.Contains(EditorSettingsCatalog.Settings, row => row.Key == key && row.Group == EditorSettingsCatalog.MODULES);
            Assert.Equal(Values.Bool(true), EditorSettingsCatalog.Usual[key]);
        }

        string folder = Path.Combine(Path.GetTempPath(), "hex-modules-settings-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(folder);
        try
        {
            string file = Path.Combine(folder, "settings.hor");
            var written = new HexSettings(file) { ModuleNotebooks = false, ModuleDesigner = false, ModulePhotos = false };
            Assert.Null(written.Save());

            var read = new HexSettings(file);
            Assert.True(read.ModuleLink);
            Assert.True(read.ModuleLocalAi);
            Assert.True(read.ModuleAgentic);
            Assert.False(read.ModuleNotebooks);
            Assert.False(read.ModuleDesigner);
            Assert.False(read.ModulePhotos);

            read.ApplyModules();
            Assert.True(HexModules.IsEnabled(HexModuleId.Link));
            Assert.False(HexModules.IsEnabled(HexModuleId.Notebooks));
            Assert.False(HexModules.IsEnabled(HexModuleId.Designer));
            Assert.False(HexModules.IsEnabled(HexModuleId.Photos));
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
    }

    [Fact]
    public void Missing_native_module_degrades_gracefully_without_throwing()
    {
        string emptyDir = Path.Combine(Path.GetTempPath(), "hex-missing-native-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(emptyDir);
        try
        {
            const string missingName = "Hex.Missing.TestModule.DoesNotExist";
            Assert.False(HexNativeModule.ExistsOnDisk(missingName, emptyDir));
            HexNativeModule loaded = HexNativeModule.TryLoad(missingName, emptyDir);
            Assert.False(loaded.IsLoaded);
            Assert.Null(loaded.ResolvedPath);
            Assert.False(string.IsNullOrWhiteSpace(loaded.LoadError));
            Assert.False(loaded.TryGetExport("hex_nb_abi_version", out nint addr));
            Assert.Equal(0, addr);
        }
        finally
        {
            Directory.Delete(emptyDir, recursive: true);
        }
    }

    [Fact]
    public void Host_registry_deactivates_disabled_hosts_and_ticks_only_active_ones()
    {
        var activeHost = new FakeModuleHost(HexModuleId.Link, active: true);
        var inactiveHost = new FakeModuleHost(HexModuleId.Designer, active: false);
        HexModules.RegisterHost(activeHost);
        HexModules.RegisterHost(inactiveHost);

        HexModules.TickActiveHosts(0.016f);
        Assert.Equal(1, activeHost.Ticks);
        Assert.Equal(0, inactiveHost.Ticks);

        HexModules.SetEnabled(HexModuleId.Link, false);
        HexModules.ReconcileHosts();
        Assert.False(activeHost.IsActive);
        Assert.Equal(1, activeHost.Deactivations);

        HexModules.TickActiveHosts(0.016f);
        Assert.Equal(1, activeHost.Ticks);
    }

    [Fact]
    public void Disabled_notebooks_module_blocks_rendering_and_returns_null_for_export_math()
    {
        HexModules.SetEnabled(HexModuleId.Notebooks, false);
        Assert.Throws<InvalidOperationException>(() => NotebookRender.Svg("<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/>", 1.0f));
        Assert.Throws<InvalidOperationException>(() => NotebookRender.Math("E=mc^2", 1.0f));
        Assert.Throws<InvalidOperationException>(() => NotebookRender.MarkdownMath("$E=mc^2$", 1.0f));
        Assert.Null(NotebookRender.MathSvg("E=mc^2", display: false));
    }

    [Fact]
    public void Pending_restart_helpers_detect_saved_changes_and_ignore_forced_off_modules()
    {
        // Active session defaults every module to enabled
        var settings = new HexSettings(Path.Combine(Path.GetTempPath(), "hex-pending-restart-" + Guid.NewGuid().ToString("N") + ".hor"));
        Assert.False(HexModules.HasPendingModuleRestart(settings));
        Assert.Equal(0, HexModules.PendingModuleRestartCount(settings));
        Assert.False(HexModules.ModuleKeyNeedsRestart("module_agentic", true));
        Assert.False(HexModules.ModuleKeyNeedsRestart("not_a_module_key", false));

        // Flipping saved settings without mutating live HexModules reports pending restart
        settings.ModuleAgentic = false;
        settings.ModuleDesigner = false;
        Assert.True(HexModules.HasPendingModuleRestart(settings));
        Assert.Equal(2, HexModules.PendingModuleRestartCount(settings));
        Assert.True(HexModules.IsConfiguredDifferent(HexModuleId.Agentic, false));
        Assert.True(HexModules.ModuleKeyNeedsRestart("module_agentic", false));
        Assert.True(HexModules.ModuleKeyNeedsRestart("module_designer", false));
        Assert.False(HexModules.ModuleKeyNeedsRestart("module_link", true));

        // Callback overload matches HexSettings count
        int callbackCount = HexModules.PendingRestartCount(key => key switch
        {
            "module_agentic" => settings.ModuleAgentic,
            "module_designer" => settings.ModuleDesigner,
            _ => true
        });
        Assert.Equal(2, callbackCount);

        // CLI-forced-off modules are ignored by pending restart checks
        HexModules.ForceOff(HexModuleId.Link);
        Assert.True(HexModules.IsForcedOff(HexModuleId.Link));
        Assert.False(HexModules.IsConfiguredDifferent(HexModuleId.Link, true));
        Assert.False(HexModules.IsConfiguredDifferent(HexModuleId.Link, false));

        // Restoring saved values back to active session state clears pending restart
        settings.ModuleAgentic = true;
        settings.ModuleDesigner = true;
        Assert.False(HexModules.HasPendingModuleRestart(settings));
        Assert.Equal(0, HexModules.PendingModuleRestartCount(settings));
    }

    [Fact]
    public void A_module_that_follows_its_switch_at_once_never_says_restart_required_or_counts_as_pending()
    {
        var settings = new HexSettings(Path.Combine(Path.GetTempPath(), "hex-no-restart-" + Guid.NewGuid().ToString("N") + ".hor"));

        // Photos switched off in the file while the session still has it on: different, but nothing waits for a restart
        settings.ModulePhotos = false;
        Assert.True(HexModules.IsConfiguredDifferent(HexModuleId.Photos, false));
        Assert.False(HexModules.NeedsRestart(HexModuleId.Photos, false));
        Assert.False(HexModules.ModuleKeyNeedsRestart("module_photos", false));
        Assert.Equal(0, HexModules.PendingModuleRestartCount(settings));
        Assert.Equal(0, HexModules.PendingRestartCount(key => key != "module_photos"));

        // A restart-only module beside it still counts, and only it
        settings.ModuleNotebooks = false;
        Assert.True(HexModules.NeedsRestart(HexModuleId.Notebooks, false));
        Assert.Equal(1, HexModules.PendingModuleRestartCount(settings));
        Assert.Equal(1, HexModules.PendingRestartCount(key => key is not ("module_photos" or "module_notebooks")));
    }

    [Fact]
    public void Restart_uses_injectable_launcher_and_closes_only_when_launch_succeeds()
    {
        (HexMode Mode, string? Folder)? launched = null;
        int closeCalls = 0;
        try
        {
            HexModes.RestartLauncher = (mode, folder) =>
            {
                launched = (mode, folder);
                return true;
            };

            Assert.True(HexModes.Restart(HexMode.Dawn, @"C:\workspace\demo", () => closeCalls++));
            Assert.Equal((HexMode.Dawn, @"C:\workspace\demo"), launched);
            Assert.Equal(1, closeCalls);

            // When launch fails, window close must not be invoked
            HexModes.RestartLauncher = (mode, folder) =>
            {
                launched = (mode, folder);
                return false;
            };

            Assert.False(HexModes.Restart(HexMode.Dusk, null, () => closeCalls++));
            Assert.Equal((HexMode.Dusk, (string?)null), launched);
            Assert.Equal(1, closeCalls);
        }
        finally
        {
            HexModes.RestartLauncher = null;
        }
    }

    private sealed class FakeModuleHost(string id, bool active) : IHexModuleHost
    {
        public string Id => id;
        public bool IsActive { get; private set; } = active;
        public int Ticks { get; private set; }
        public int Deactivations { get; private set; }

        public void Activate() => IsActive = true;
        public void Deactivate() { IsActive = false; Deactivations++; }
        public void Tick(float dt) => Ticks++;
    }
}
