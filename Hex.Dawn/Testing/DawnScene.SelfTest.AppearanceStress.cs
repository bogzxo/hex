using Hex.Shell;

using Horizon.Platform;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private const string APPEARANCE_STRESS_SUITE = "appearance-stress";
    private bool? appearanceStressContrast;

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
