using Hex.Shell;

using Horizon.Platform;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private const string APPEARANCE_STRESS_SUITE = "appearance-stress";
    private bool? appearanceStressContrast;

    private void TestAppearanceSaveBurst(HexPointerScript test)
    {
        string path = Path.Combine(testFolder, "appearance-stress-settings.hor");
        HexSettings? before = null;
        string? beforePath = null;
        bool beforeDeferred = false, beforeWatching = false, hitRetry = false;
        FileStream? held = null;

        bool LatestOnDisk()
        {
            if (!File.Exists(path) || SettingsBeingKept || settings.Theme != HexLooks.VISUAL_STUDIO_THEME || settings.Material != "solid")
                return false;
            var saved = new HexSettings(path);
            return saved.Theme == settings.Theme && saved.Material == settings.Material;
        }

        test.Run(() =>
        {
            FlushZoomSettings();
            before = settings;
            beforePath = settingsFile;
            beforeDeferred = settingsSaveDeferred;
            beforeWatching = settingsWatched is not null;

            settings = new HexSettings(path);
            if (settings.Save() is { } problem)
                throw new IOException(problem);
            settingsFile = path;
            WatchSettingsFile();
            settingsSaveDeferred = true;

            // Readers with an older sharing mode can veto an atomic replace. Hold one across the initial save attempt.
            held = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
            for (int choice = 0; choice < 20; choice++)
                PickLook(choice % 2 == 0 ? HexLooks.WindowsAero : HexLooks.VisualStudio);
        });
        test.WaitFor(() => settingsWriteWarned && zoomSettingsPending == settings, 5.0f);
        test.Run(() =>
        {
            hitRetry = settingsWriteWarned && zoomSettingsPending == settings;
            held?.Dispose();
        });
        test.WaitFor(LatestOnDisk, 8.0f);
        test.Check("appearance-stress: twenty rapid look changes survive a blocked save and keep the last look on disk", () =>
            hitRetry && LatestOnDisk());

        test.Run(() =>
        {
            held?.Dispose();
            FlushZoomSettings();
            StopWatchingSettings();
            HexSettings changed = settings;
            settings = before ?? settings;
            settingsFile = beforePath;
            settingsSaveDeferred = beforeDeferred;
            if (beforeWatching)
                WatchSettingsFile();
            ApplyReadSettings(changed);
        });
    }

    private void TestAppearanceStress(HexPointerScript test)
    {
        if (!OperatingSystem.IsWindows())
            return;

        const int cycles = 200;
        HexAppearance.ContrastColors contrastColors = HexAppearance.ReadContrastColors();
        (string Theme, string Mode, string Material) saved = (string.Empty, string.Empty, string.Empty);
        long frameBefore = 0;
        int nativeActivations = 0;
        test.Run(() =>
        {
            saved = (settings.Theme, settings.ThemeMode, settings.Material);
            settings.ThemeMode = "dark";
            OpenSettings(EditorSettingsCatalog.LOOKS);
        });
        test.WaitFor(() => SettingsPage is not null, 3);

        for (int cycle = 1; cycle <= cycles; cycle++)
        {
            Step(cycle, "solstice", "solstice", "glass", contrast: true);
            Step(cycle, "graphite", "graphite", "glass", contrast: false);
            Step(cycle, "fluent", "acrylic", "acrylic", contrast: false);
            Step(cycle, "classic", "dark", "solid", contrast: false);
        }

        // Acrylic through a run of looks and back, light and dark, contrast and a square look between: the glass comes back
        // each time, DWM never left refusing it for good, the fade never left opaque, and its tint the look's own tone
        string[] modes = ["dark", "light"];
        string[] families = ["fluent", "solstice", "visual_studio", "graphite", "classic"];
        for (int round = 0; round < 12; round++)
        {
            string family = families[round % families.Length], mode = modes[round % 2];
            bool contrast = round % 5 == 4;
            test.Run(() =>
            {
                appearanceStressContrast = contrast;
                settings.ThemeMode = mode;
                settings.Theme = family;
                settings.Material = "acrylic";
                AppearanceSettingChanged();
                Engine.WindowManager.RequestUncappedFrames(0.2);
            });
            test.Settle(0.25f);
        }
        test.Run(() =>
        {
            appearanceStressContrast = false;
            settings.ThemeMode = "dark";
            settings.Theme = "fluent";
            settings.Material = "acrylic";
            AppearanceSettingChanged();
        });
        test.WaitFor(() => WindowsBackdrop.State is not (WindowsBackdrop.Status.WaitingForSurface or WindowsBackdrop.Status.WaitingForFrame), 3);
        test.Check("appearance-stress: after a dozen looks Acrylic is back, DWM not left refusing it and the fade not left opaque", () =>
            !WindowsBackdrop.FrameFailed && Appearance.ChosenMaterial == "acrylic"
            && (Appearance.Material != "acrylic" || (WindowsBackdrop.State == WindowsBackdrop.Status.Active && frame.Fallback == 0.0f))
            && WindowsBackdrop.AcrylicTint is { } tint && compositor.Skin is { } skin
            && MathF.Abs(tint.X - skin.FieldColor.X) < 0.01f && MathF.Abs(tint.Z - skin.FieldColor.Z) < 0.01f);

        TestAppearanceSaveBurst(test);

        test.Run(() =>
        {
            CloseSettings();
            (settings.Theme, settings.ThemeMode, settings.Material) = saved;
            AppearanceSettingChanged();
            appearanceStressContrast = null;
            AppearanceSettingChanged();
            Console.WriteLine($"[Hex self-test] appearance-stress completed {cycles} cycles, Acrylic active in {nativeActivations}.");
        });

        void Step(int cycle, string family, string theme, string material, bool contrast)
        {
            bool Rendered() => Volatile.Read(ref compositor.Statistics.Frames) >= frameBefore + 3 &&
                Appearance.SystemColors == contrast && Appearance.ChosenMaterial == material &&
                (contrast ? Appearance.Material == "solid" && compositor.Skin?.Palette.Panel == contrastColors.Background
                    : compositor.Skin?.Theme == theme && (material != "glass" || Appearance.Material == "glass")) &&
                (material != "acrylic" || WindowsBackdrop.State is not
                    (WindowsBackdrop.Status.WaitingForSurface or WindowsBackdrop.Status.WaitingForFrame));

            test.Run(() =>
            {
                frameBefore = Volatile.Read(ref compositor.Statistics.Frames);
                appearanceStressContrast = contrast;
                settings.Theme = family;
                settings.Material = material;
                AppearanceSettingChanged();
                SettingsPage?.GoTo(material == "solid" ? EditorSettingsCatalog.THEME : EditorSettingsCatalog.MATERIAL);
                RefreshAppearanceSettings();
                Engine.WindowManager.RequestUncappedFrames(0.2);
            });
            test.WaitFor(Rendered, 3);
            test.Check($"appearance-stress {cycle}: {family}, {material}, contrast {contrast}", Rendered);
            if (material == "acrylic")
                test.Run(() => nativeActivations += WindowsBackdrop.State == WindowsBackdrop.Status.Active ? 1 : 0);
        }
    }
}
