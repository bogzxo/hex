using System.Reflection;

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
        Assert.NotEmpty(HexModuleCatalog.BuiltIns);
        foreach (HexModule module in HexModuleCatalog.BuiltIns)
        {
            Assert.Same(module, HexModuleCatalog.Find(module.Id));
            Assert.Equal($"module_{module.Id}", module.SettingKey);
            Assert.Equal(module.DefaultEnabled, new HexSettings(null).ModuleEnabled(module.Id));
        }

        HexModuleDescriptor notebooks = HexModuleCatalog.Find("NOTEBOOKS")!;
        Assert.Equal([HexModuleId.Graphics], notebooks.Requires);
        Assert.Null(notebooks.NativeLibrary);
        Assert.Empty(notebooks.OwnedNativeFiles);
        HexModuleDescriptor graphics = HexModuleCatalog.Find(HexModuleId.Graphics)!;
        Assert.Equal("Hex.Notebooks.Render", graphics.NativeLibrary);
        Assert.Contains("Hex.Notebooks.Render", graphics.OwnedNativeFiles);
        Assert.True(HexModuleCatalog.Find(HexModuleId.Agentic)!.RestartRequired);
        // Every module built into Dawn at start changes on a restart, only Photos follows its switch at once
        foreach (string id in new[] { HexModuleId.Link, HexModuleId.LocalAi, HexModuleId.Notebooks, HexModuleId.Designer, HexModuleId.Horizon })
            Assert.True(HexModuleCatalog.Find(id)!.RestartRequired, id);

        // Hex Photos is a program of its own, no native library to leave out and nothing to restart
        HexModuleDescriptor photos = HexModuleCatalog.Find(HexModuleId.Photos)!;
        Assert.Equal(("modules.photos_title", "modules.photos_help"), (photos.TitleKey, photos.HelpKey));
        Assert.False(photos.RestartRequired);
        Assert.Null(photos.NativeLibrary);
        Assert.Equal(HexModuleId.Graphics, HexModuleCatalog.All[^1].Id);
    }

    [Fact]
    public void A_registered_module_appends_settings_to_warm_catalogs()
    {
        const string id = "test_extra_module", section = "Hex · Extra module";
        var number = new ModuleNumber("test_extra_number", 2.0f, section, 1.0f, 4.0f, Scope: ModuleSettingScope.Workspace);
        var link = new ModuleSettingLink("test_extra_link", section, "persistent_process", "settings_catalog.photos_persistent_button");
        var module = new HexModule(id, defaultEnabled: false, settings: [number, link]);
        var existing = new HexSettings(null);
        Assert.Null(existing.ValueOf(number.Key));
        Assert.DoesNotContain(EditorSettingsCatalog.Settings, row => row.Key == number.Key);

        HexModuleCatalog.Register(module);
        try
        {
            Assert.Equal(new NumberValue(number.Default), existing.ValueOf(number.Key));
            Assert.Equal(new NumberValue(number.Default), EditorSettingsCatalog.Usual[number.Key]);
            Assert.Equal(section, EditorSettingsCatalog.Settings.Single(row => row.Key == number.Key).Group);
            Assert.Equal(link.TargetKey, EditorSettingsCatalog.ModuleLinkTarget(link.Key));
            Assert.Contains(section, EditorSettingsCatalog.Sections);
            Assert.Equal([module.SettingKey, number.Key], existing.EditorValues().Keys.TakeLast(2));
            Assert.False(HexSettings.IsWorkspaceKey(module.SettingKey));
            Assert.True(HexSettings.IsWorkspaceKey(number.Key));
            Assert.False(existing.ModuleEnabled(id));
            Assert.Null(existing.ValueOf(link.Key));

            Assert.True(existing.TryApply(number.Key, new NumberValue(99.0f)));
            HexSettings copy = existing.Snapshot();
            existing.Set(number, 3.0f);
            Assert.Equal(4.0f, copy.Get(number));
            Assert.Equal(3.0f, existing.Get(number));
        }
        finally
        {
            HexModuleCatalog.RemoveRuntimeDefinitionForTests(id);
        }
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
        Assert.Equal([EditorSettingsCatalog.MODULES, EditorSettingsCatalog.PHOTOS, EditorSettingsCatalog.HORIZON, EditorSettingsCatalog.STARTUP, WindowsSource.GROUP, EditorSettingsCatalog.DISCORD], hex);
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
        foreach (HexModule module in HexModuleCatalog.BuiltIns)
        {
            Assert.False(HexSettings.IsWorkspaceKey(module.SettingKey));
            Assert.Contains(EditorSettingsCatalog.Settings, row => row.Key == module.SettingKey && row.Group == EditorSettingsCatalog.MODULES);
            Assert.Equal(Values.Bool(module.DefaultEnabled), EditorSettingsCatalog.Usual[module.SettingKey]);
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
    public void Live_hooks_follow_configured_transitions_and_a_host_is_created_on_demand()
    {
        HexModule photos = PhotosModule.Definition;
        int enabled = 0, disabled = 0, created = 0;
        using var on = HexModules.OnEnabled(photos.Id, () => enabled++, runForCurrentState: true);
        using var off = HexModules.OnDisabled(photos.Id, () => disabled++);
        HexModules.RegisterHost(photos.Id, () =>
        {
            created++;
            return new FakeModuleHost(photos.Id, active: false);
        });

        Assert.Equal(1, enabled);
        Assert.Equal(0, disabled);
        HexModules.ApplyConfiguredTransition(photos, previous: true, current: false);
        HexModules.ApplyConfiguredTransition(photos, previous: false, current: false);
        Assert.Equal(1, disabled);
        Assert.Null(HexModules.ActivateHost(photos.Id));

        HexModules.ApplyConfiguredTransition(photos, previous: false, current: true);
        Assert.Equal(2, enabled);
        Assert.Equal(0, created);
        Assert.True(HexModules.ActivateHost(photos.Id)!.IsActive);
        Assert.Equal(1, created);
    }

    [Fact]
    public void Disabled_graphics_module_blocks_rendering_and_returns_null_for_export_math()
    {
        HexModules.SetEnabled(HexModuleId.Graphics, false);
        Assert.Throws<InvalidOperationException>(() => GraphicsRender.Svg("<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/>", 1.0f));
        Assert.Throws<InvalidOperationException>(() => GraphicsRender.Math("E=mc^2", 1.0f));
        Assert.Throws<InvalidOperationException>(() => GraphicsRender.MarkdownMath("$E=mc^2$", 1.0f));
        Assert.Null(GraphicsRender.MathSvg("E=mc^2", display: false));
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

    [Fact]
    public void IsEnabled_sees_HexAi_Force_immediately_even_after_a_warm_snapshot()
    {
        FieldInfo decidedField = typeof(HexAi).GetField("decided", BindingFlags.NonPublic | BindingFlags.Static)!;
        PropertyInfo offProp = typeof(HexAi).GetProperty(nameof(HexAi.Off), BindingFlags.Public | BindingFlags.Static)!;
        bool wasDecided = (bool)decidedField.GetValue(null)!;
        bool wasOff = (bool)offProp.GetValue(null)!;
        try
        {
            offProp.SetValue(null, false);
            decidedField.SetValue(null, false);
            HexModules.ResetForTests();

            // Warm the snapshot before forcing AI off
            Assert.True(HexModules.IsEnabled(HexModuleId.Agentic));
            Assert.True(HexModules.IsEnabled(HexModuleId.LocalAi));
            Assert.True(HexModules.IsEnabled(HexModuleId.Link));

            HexAi.Force();

            Assert.False(HexModules.IsEnabled(HexModuleId.Agentic));
            Assert.False(HexModules.IsEnabled(HexModuleId.LocalAi));
            Assert.True(HexModules.IsEnabled(HexModuleId.Link));
        }
        finally
        {
            offProp.SetValue(null, wasOff);
            decidedField.SetValue(null, wasDecided);
            HexModules.ResetForTests();
        }
    }

    [Fact]
    public void PredictionSettings_On_returns_false_when_LocalAi_is_forced_off_even_when_HexAi_Off_is_false()
    {
        Assert.False(HexAi.Off);
        var settings = new HexSettings(null) { EditPredictions = true, EditPredictionsModel = "zeta" };
        Assert.True(PredictionSettings.On(settings));
        Assert.True(PredictionSettings.On(settings, "csharp"));

        HexModules.ForceOff(HexModuleId.LocalAi);

        Assert.False(HexAi.Off);
        Assert.False(PredictionSettings.On(settings));
        Assert.False(PredictionSettings.On(settings, "csharp"));
    }

    [Fact]
    public void Runtime_registered_custom_modules_with_requires_update_IsEnabled_immediately_and_built_ins_allocate_zero()
    {
        var prereq = new HexModule("test_snapshot_prereq", defaultEnabled: true, restartRequired: false);
        var dependent = new HexModule("test_snapshot_dependent", defaultEnabled: true, restartRequired: false, requires: [prereq.Id]);
        HexModuleCatalog.Register(prereq);
        HexModuleCatalog.Register(dependent);
        try
        {
            Assert.True(HexModules.IsEnabled(prereq.Id));
            Assert.True(HexModules.IsEnabled(dependent.Id));

            HexModules.SetEnabled(prereq.Id, false);
            Assert.False(HexModules.IsEnabled(prereq.Id));
            Assert.False(HexModules.IsEnabled(dependent.Id));

            HexModules.SetEnabled(prereq.Id, true);
            Assert.True(HexModules.IsEnabled(dependent.Id));
            Assert.True(HexModules.IsEnabled("LINK"));
            Assert.True(HexModules.IsEnabled("Local_Ai"));

            // Warm snapshot and JIT before checking zero-allocation built-in path
            _ = HexModules.IsEnabled(HexModuleId.Link);
            _ = HexModules.IsEnabled("LINK");
            long before = GC.GetAllocatedBytesForCurrentThread();
            for (int i = 0; i < 1000; i++)
            {
                if (!HexModules.IsEnabled(HexModuleId.Link) || !HexModules.IsEnabled(HexModuleId.LocalAi)
                    || !HexModules.IsEnabled(HexModuleId.Agentic) || !HexModules.IsEnabled(HexModuleId.Notebooks)
                    || !HexModules.IsEnabled(HexModuleId.Designer) || !HexModules.IsEnabled(HexModuleId.Photos)
                    || !HexModules.IsEnabled(HexModuleId.Horizon) || !HexModules.IsEnabled(HexModuleId.Graphics))
                    Assert.Fail("Expected all built-in modules to be enabled.");
            }
            long allocated = GC.GetAllocatedBytesForCurrentThread() - before;
            Assert.Equal(0, allocated);
        }
        finally
        {
            HexModuleCatalog.RemoveRuntimeDefinitionForTests(dependent.Id);
            HexModuleCatalog.RemoveRuntimeDefinitionForTests(prereq.Id);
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
