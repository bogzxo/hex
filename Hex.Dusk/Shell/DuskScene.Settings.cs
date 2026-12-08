using System.Diagnostics;
using System.Globalization;

using Hex.Core;
using Hex.Core.Modules;
using Hex.Shell;

using Horizon.HIDL.Runtime;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dusk;

// The Settings window (Ctrl+,), the same one for all of Hex. The terminal section is applied as it changes and the
// editor section written to the file for Dawn to reload (its effects and its picture are Dusk's too and applied here). The same
// window Dawn shows, one search over all of it.
internal sealed partial class DuskScene
{
    private SettingsWindow? settingsView;
    private Action? stopWatchingSettingsAppearance;
    private OllamaModelPicker? ollamaModels;
    private ModulesRestartPanel? modulesRestartPanel;
    private readonly ModuleSettingsUi moduleSettings = new();
    private (FileSectionSource Source, NumberValue Value, long Due)? pendingAeroIntensity;

    private void PreviewAeroIntensity(FileSectionSource source, NumberValue value)
    {
        if (!shared.TryApply(HexAeroColors.IntensityKey, value))
            return;

        pendingAeroIntensity = (source, new NumberValue(shared.AeroIntensity), Stopwatch.GetTimestamp() + Stopwatch.Frequency / 6);
        ApplyEffects();
        Engine.WindowManager.RequestSmooth();
    }

    private void WriteAeroIntensity(bool force = false)
    {
        if (pendingAeroIntensity is not { } pending)
            return;

        if (!force && Stopwatch.GetTimestamp() < pending.Due)
        {
            Engine.WindowManager.RequestSmooth();
            return;
        }

        pendingAeroIntensity = null;
        pending.Source.Set(HexAeroColors.IntensityKey, pending.Value);
    }

    private void InitializeModuleSettings()
    {
        var editor = new HexSettings(host.Settings.Path);
        HexAi.Decide(editor.NoAi);
        editor.ApplyModules();
    }

    private bool ApplyModuleSettings(HexSettings target, IReadOnlyList<HexModuleChange> changes)
    {
        target.ApplyModuleChoices(changes);
        if (target.Save() is { } problem)
        {
            Notify(problem, error: true);
            return false;
        }

        HexModules.ApplyModuleChoices(changes);
        refreshDuskAppearance?.Invoke();
        return true;
    }

    // The part of the settings that's the terminal's, what Dusk's window is for
    private const string TERMINAL_PART = "Terminal";

    /// <summary>The editor's rows Dusk's window shows, those Dawn's does but the one that opens the Local AI window, which Dusk hasn't got.</summary>
    internal static UISetting[] DuskEditorRows => [.. EditorSettingsCatalog.Shown.Where(row => row.Key != EditorSettingsCatalog.LOCAL_AI_WINDOW)];

    /// <summary>The page while it is up, for the self test.</summary>
    internal SettingsPage? SettingsPage => settingsView?.Window.Parent is not null ? settingsView.Page : null;

    private void ShowSettings() => ShowSettings(null);

    private void ShowSettings(string? section)
    {
        if (chooser is { IsOpen: true })
            chooser.Close();

        if (settingsView is { Window.Parent: not null } open)
        {
            open.Window.BringToFront();
            if (section is not null)
                open.Page.GoTo(section);
            open.Page.Search.Focus();
            return;
        }

        // The editor section, written for Dawn, its effects and picture applied here as they change. Local AI's rows are
        // the Local AI window's, which is Dawn's, so neither they nor the row that opens it are here
        HexSettings appearance = new(host.Settings.Path);
        var editor = new FileSectionSource(host.Settings.Path, SettingsSections.EDITOR,
            [.. DuskEditorRows.Select(row => row.Key == "theme" ? ThemeCards.Row(appearance.Theme) : row)],
            EditorSettingsCatalog.Usual);
        editor.SaveFailed = problem => Notify(problem, error: true);
        editor.Pressed = (key, which) =>
        {
            if (key == "appearance_code_text")
                settingsView?.Reveal(which == 0 ? "code_font" : "code_zoom");
            else if (key == "panels")
                PutEditorPanelsBack();
            else if (which == 0 && EditorSettingsCatalog.ModuleLinkTarget(key) is { } target)
                settingsView?.Reveal(target);
            else if (key == EditorSettingsCatalog.PHOTOS_DEFAULT)
            {
                if (settingsView is { } photosView)
                    PhotosDefaultApp.Press(photosView.Page, which, said => Notify(said, error: true));
            }
            else
                SettingPressed(editor, key, which);
        };
        editor.Changed = () =>
        {
            float previousSize = appearance.InterfaceSize;
            appearance = new(host.Settings.Path);
            if (appearance.InterfaceSize != previousSize)
            {
                SetInterfaceSize(appearance.InterfaceSize);
                host.SaveSettings();
            }
            ReadEffects();
            ReadBackdrop();
            RefreshDuskAppearance(appearance);
            RefreshModuleRestartUi(editor);
        };

        // Editor · Text as well, the tab size and the rest Dawn applies to its files, written into the same section.
        // Each source keeps the keys of the section it doesn't have, so the two write side by side
        var text = new FileSectionSource(host.Settings.Path, SettingsSections.EDITOR, EditorSettingsCatalog.Text, EditorSettingsCatalog.Usual)
        {
            SaveFailed = problem => Notify(problem, error: true)
        };

        if (!HexAi.Off)
            ollamaModels = new();
        settingsView = new SettingsWindow(
            SettingsPageTexts.FormatShortcuts(
                [new SettingsPageTexts.AppearanceTerminalSource(host), new EditorSettingsSource(this, editor, () => appearance), text,
                    new WindowsSource(), new DefaultTerminalSource(said => Notify(said, error: true))]),
            CloseSettings, EditorSettingsCatalog.Parts, sections: EditorSettingsCatalog.Sections, texts: SettingsPageTexts.Make());

        // Dusk's window is the terminal's, the other parts fold away the first time it opens and a search puts the
        // terminal's rows a little over the rest
        settingsView.Page.HomePart = TERMINAL_PART;

        // The default photo viewer's row says what the registry has now, swapped before the page is built
        PhotosDefaultApp.Sync(settingsView.Page);
        SettingsPageTexts.ConfigureAppearance(settingsView.Page, () => appearance, ReadDuskAppearanceEnvironment);
        refreshDuskAppearance = () =>
        {
            appearance = new(host.Settings.Path);
            RefreshDuskAppearance(appearance);
        };
        followDuskSettingsPage = saved =>
        {
            appearance = saved;
            RefreshDuskAppearance(appearance);
            RefreshModuleRestartUi(editor);
        };
        moduleSettings.Configure(settingsView.Page, () => appearance);
        settingsView.Window.Color = compositor.Skin?.Palette.Raised;
        settingsView.Window.Glass = Glassy ? HexGlass.Window(popupGlass) : frame.AcrylicPopup;

        chrome.Root.Add(settingsView.Window);

        // Optional modules are restart-only; show a themed restart banner when changes are pending
        modulesRestartPanel = new ModulesRestartPanel(640.0f, RestartHexForModules);
        settingsView.SetPanel(EditorSettingsCatalog.MODULES, modulesRestartPanel);
        RefreshModuleRestartUi(editor);

        // The profiles of how Hex looks over all of it, see DuskScene.Looks
        AddLookPicker(settingsView);
        stopWatchingSettingsAppearance = SettingsPageTexts.WatchAppearance(() =>
        {
            settingsView?.Refresh();
            lookPicker?.Refresh();
        });
        if (section is null)
            settingsView.Page.GoToPart(TERMINAL_PART);
        else
            settingsView.Page.GoTo(section);
        settingsView.Page.Search.Focus();
    }

    private void PutEditorPanelsBack()
    {
        HexSettings editor = new(host.Settings.Path);
        editor.LeftWidth = editor.RightWidth = editor.LayersHeight = editor.PanelHeight = 0;
        editor.NoonFleetWidth = editor.NoonContextWidth = 0;
        editor.Save();
        Say(HexText.Get("sides.panels_reset"));
    }

    // Dusk writes Dawn's section directly, so it must translate the key at the file boundary itself.
    private sealed class EditorSettingsSource(DuskScene dusk, FileSectionSource file, Func<HexSettings> settings) : ISettingsSource
    {
        public string Section => file.Section;
        public IReadOnlyList<UISetting> Settings => file.Settings;
        public bool IsModified(string key) => key switch
        {
            "glass_style" => false,
            "interface_size" => settings().InterfaceSize != 1,
            _ => file.IsModified(key)
        };
        public IRuntimeValue? Default(string key) => key == "interface_size" ? new StringValue("100%") : file.Default(key);
        public void Reset(string key)
        {
            if (HexModuleCatalog.FindSettingKey(key) is { } module)
                Set(key, Values.Bool(module.DefaultEnabled));
            else if (key == HexAeroColors.ColorKey && Default(key) is { } usual)
                Set(key, usual);
            else
            {
                dusk.WriteAeroIntensity(force: true);
                file.Reset(key);
            }
        }
        public void Press(string key, int which) => file.Press(key, which);

        public IRuntimeValue? Get(string key) => key switch
        {
            HexAeroColors.IntensityKey when dusk.pendingAeroIntensity is { } pending => pending.Value,
            "glass_style" => new StringValue(MaterialCards.GlassStyle(settings())),
            "interface_size" => new StringValue($"{settings().InterfaceSize * 100:0}%"),
            EditorSettingsCatalog.PREDICTION_KEY => new StringValue(ReadPredictionKey(file.Get(key)) ?? string.Empty),
            _ => file.Get(key)
        };

        public void Set(string key, IRuntimeValue value)
        {
            if (key == HexAeroColors.IntensityKey && value is NumberValue intensity)
            {
                dusk.PreviewAeroIntensity(file, intensity);
                return;
            }
            dusk.WriteAeroIntensity(force: true);
            if (key == HexAeroColors.ColorKey && value is StringValue)
            {
                var saved = new HexSettings(dusk.host.Settings.Path);
                if (saved.TryApply(key, value))
                    ((IHexLookOwner)dusk).Keep(saved, null, apply: true);
                return;
            }

            if (value is BooleanValue flag && HexModuleCatalog.FindSettingKey(key) is { } module)
            {
                dusk.moduleSettings.Change(dusk.chrome, module, flag.Value, () => new HexSettings(dusk.host.Settings.Path),
                    dusk.ApplyModuleSettings, () => dusk.RefreshModuleRestartUi(file));
                return;
            }
            switch (key, value)
            {
                case ("theme", StringValue { Value: ThemeCards.More }):
                    dusk.ChooseDuskTheme();
                    return;
                case ("glass_style", StringValue style):
                    if (style.Value is "fluid" or "frosted")
                    {
                        HexSettings kept = new(dusk.host.Settings.Path);
                        MaterialCards.SetGlassStyle(kept, style.Value);
                        ((IHexLookOwner)dusk).Keep(kept, null, apply: true);
                    }
                    return;
                case ("interface_size", StringValue size) when float.TryParse(size.Value.TrimEnd('%'),
                    NumberStyles.Float, CultureInfo.CurrentCulture, out float percent):
                    file.Set(key, new NumberValue(HexFrame.NearestScale(percent / 100)));
                    return;
            }
            if (key != EditorSettingsCatalog.PREDICTION_KEY)
            {
                file.Set(key, value);
                return;
            }

            if (value is not StringValue text)
                return;

            string entered = text.Value.Trim();
            // Submitting the empty box must preserve an unreadable key. Reset can still remove it explicitly.
            if (entered.Length == 0 && ReadPredictionKey(file.Get(key)) is null)
                return;

            file.Set(key, new StringValue(PredictionKey.Wrap(entered)));
        }

        private static string? ReadPredictionKey(IRuntimeValue? value)
        {
            if (value is not StringValue stored)
                return string.Empty;

            try
            {
                string key = PredictionKey.Unwrap(stored.Value, out bool failed);
                return failed ? null : key;
            }
            catch (HexLinkSecretsUnavailableException)
            {
                return null;
            }
        }
    }

    private void CloseSettings()
    {
        if (settingsView?.Window is { Parent: { } parent } window)
            parent.Remove(window);
        ollamaModels?.Update(null);
        ollamaModels = null;
        stopWatchingSettingsAppearance?.Invoke();
        stopWatchingSettingsAppearance = null;
        settingsView = null;
        lookPicker = null;
        refreshDuskAppearance = null;
        followDuskSettingsPage = null;
        modulesRestartPanel = null;
        panel.FocusedView?.Focus();

        // The editor's section has the effects and the picture, which are Dusk's too
        ReadEffects();
        ReadBackdrop();
    }

    private static bool ConfiguredModuleValue(FileSectionSource editor, string key) =>
        editor.Get(key) is BooleanValue flag
            ? flag.Value
            : EditorSettingsCatalog.Usual.GetValueOrDefault(key) is not BooleanValue { Value: false };

    private void RefreshModuleRestartUi(FileSectionSource editor)
    {
        modulesRestartPanel?.SetPending(HexModules.PendingRestartCount(key => ConfiguredModuleValue(editor, key)));
        settingsView?.Page.Refresh();
    }

    private void RestartHexForModules()
    {
        HexModes.Restart(HexMode.Dusk, null, () => Quit(0));
    }
}
