using Hex.Core.Modules;
using Hex.Shell;

using Horizon.HIDL.Runtime;
using Horizon.UI.Components;

namespace Hex.Dawn;

// Optional modules in Hex · Modules: built-in modules registered and enabled by default,
// surfaced in Settings, lazy Designer stage disabled while editing code, restart-only toggling with
// "Restart required" row notes, themed Restart Hex button (both in the Modules panel and top scope bar),
// clicking a boolean row itself to toggle, and clean state restoration.
internal sealed partial class DawnScene
{
    private void TestModules(HexPointerScript test)
    {
        bool linkWas = settings.ModuleLink;
        bool localAiWas = settings.ModuleLocalAi;
        bool agenticWas = settings.ModuleAgentic;
        bool notebooksWas = settings.ModuleNotebooks;
        bool designerWas = settings.ModuleDesigner;
        bool photosWas = settings.ModulePhotos;

        IReadOnlyList<HexModule> modules = HexModuleCatalog.BuiltIns;
        string[] allKeys = [.. modules.Select(module => module.SettingKey)];

        test.Run(() => ShowFace(HexFace.Dawn));
        OnCode(test, dataFile);

        // 1. Catalog and defaults
        test.Check("modules: built-in modules start with their catalog defaults", () =>
            modules.All(module => HexModules.IsEnabled(module.Id) == module.DefaultEnabled));

        // 2. Settings UI shows all module toggles in Hex · Modules
        test.Run(() => OpenSettings(EditorSettingsCatalog.MODULES));
        test.WaitFor(() => SettingsWindow is { Visible: true } && SettingsPage is not null, 2.0f);
        test.Wait();

        test.Check("modules: Hex · Modules contains all module settings", () =>
            SettingsPage is { } page
            && allKeys.All(key => page.Settings.Any(setting => setting.Key == key && setting.Group == EditorSettingsCatalog.MODULES)));

        test.Check("modules: no pending restart notice or restart button before any module toggle changes", () =>
            !ModuleRestartButtonVisible
            && ModulesRestartPanel is { HasPending: false }
            && allKeys.Where(key => key != "module_notebooks").All(key => SettingsPage?.NoteShown(key) is null));

        test.Run(() => SettingsPage!.Find("@id:module_agentic"));
        test.Wait();
        test.Check("modules: searching @id:module_agentic in Settings shows the matching module toggle", () =>
            SettingsPage is { RowsShown: 1 } page && page.IsRowShown("module_agentic"));

        test.Run(() => SettingsPage!.Find("@section:modules"));
        test.Wait();
        test.Check("modules: searching @section:modules shows all module toggles", () =>
            SettingsPage is { } page && page.RowsShown == allKeys.Length && allKeys.All(page.IsRowShown));

        test.Run(() => SettingsPage!.Find(string.Empty));
        test.Wait();

        // 3. Lazy Designer stage: while viewing a code file, the 2nd UICompositor is disabled
        test.Check("modules: while viewing code, Designer stage compositor and backdrop are disabled", () =>
            document.IsText && !stage.Enabled && !backdrop.Enabled);

        // 4. Toggling optional modules saves preference without mutating live HexModules, shows "Restart required" + Restart button
        test.Run(() =>
        {
            SettingsPage!.Enter("module_agentic", Values.Bool(false));
            SettingsPage.Enter("module_designer", Values.Bool(false));
            SettingsPage.Enter("module_notebooks", Values.Bool(false));
        });
        test.Wait();
        test.Check("modules: toggling module_agentic, module_designer, module_notebooks saves settings without mutating live HexModules", () =>
            !settings.ModuleAgentic
            && !settings.ModuleDesigner
            && !settings.ModuleNotebooks
            && HexModules.IsEnabled(HexModuleId.Agentic)
            && HexModules.IsEnabled(HexModuleId.Designer)
            && HexModules.IsEnabled(HexModuleId.Notebooks)
            && AgenticEnabled);

        string restartLabel = Said("settings_page.restart_required");
        test.Check("modules: pending module toggles show Restart required note and reveal themed Restart Hex buttons", () =>
            SettingsPage is { } page
            && page.NoteShown("module_agentic") == restartLabel
            && page.NoteShown("module_designer") == restartLabel
            && page.NoteShown("module_notebooks") == Said("modules.needs", ("names", "Graphics"))
            && page.StatusShown("module_notebooks") == restartLabel
            && page.NoteShown("module_link") is null
            && ModuleRestartButtonVisible
            && ModulesRestartPanel is { PendingCount: 3, RestartButton.Visible: true });

        // 5. Clicking a boolean setting row itself (title area, not its toggle) toggles the flag
        test.Run(() => SettingsPage!.Find("@id:module_link"));
        test.Wait();
        test.Click(() => SettingsPage?.RowParts("module_link") is { } parts ? chrome.ToWorld(parts.Title.Center) : test.Pointer.Position);
        test.Wait();
        test.Check("modules: clicking the module_link row itself toggles the setting and marks it Restart required", () =>
            !settings.ModuleLink
            && HexModules.IsEnabled(HexModuleId.Link)
            && SettingsPage?.NoteShown("module_link") == restartLabel
            && ModuleRestartButtonVisible
            && ModulesRestartPanel is { PendingCount: 4 });

        // 6. Clicking the themed Restart Hex button invokes HexModes.Restart cleanly (intercepted via RestartLauncher)
        (HexMode Mode, string? Folder)? restartRequested = null;
        test.Run(() =>
        {
            HexModes.RestartLauncher = (mode, folder) =>
            {
                restartRequested = (mode, folder);
                return false; // keep the self-test window open
            };
            try
            {
                ModuleRestartButton?.OnPressed?.Invoke();
            }
            finally
            {
                HexModes.RestartLauncher = null;
            }
        });
        test.Wait();
        test.Check("modules: themed Restart Hex button invokes HexModes.Restart for Dawn", () =>
            restartRequested is { Mode: HexMode.Dawn });

        // 7. Toggling all modules back to active session state clears Restart required and hides the Restart button
        test.Run(() =>
        {
            SettingsPage!.Find(string.Empty);
            SettingsPage.Enter("module_link", Values.Bool(linkWas));
            SettingsPage.Enter("module_local_ai", Values.Bool(localAiWas));
            SettingsPage.Enter("module_agentic", Values.Bool(agenticWas));
            SettingsPage.Enter("module_notebooks", Values.Bool(notebooksWas));
            SettingsPage.Enter("module_designer", Values.Bool(designerWas));
        });
        test.Wait();
        test.Check("modules: toggling modules back to session state clears Restart required and hides Restart buttons", () =>
            SettingsPage is { } page
            && allKeys.Where(key => key != "module_notebooks").All(key => page.NoteShown(key) is null)
            && !ModuleRestartButtonVisible
            && ModulesRestartPanel is { PendingCount: 0, RestartButton.Visible: false });

        // 8. Hex · Photos shows Hex Photos' rows only while its module is on
        test.Check("modules: with module_photos on, Hex · Photos has its rows", () =>
            !photosWas || SettingsPage is { } page && page.IsRowShown("photos_fit") && page.IsRowShown("photos_smooth"));

        // The default photo viewer's row on Windows only, second, saying what the registry has. Never pressed here, its
        // buttons write the real registry
        test.Check("modules: the default photo viewer row is second in Hex · Photos on Windows, and says what the registry has", () =>
            SettingsPage is { } page && (OperatingSystem.IsWindows()
                ? page.Settings.Where(setting => setting.Group == EditorSettingsCatalog.PHOTOS).Select(setting => setting.Key).Take(2)
                      .SequenceEqual([EditorSettingsCatalog.PHOTOS_PERSISTENT, EditorSettingsCatalog.PHOTOS_DEFAULT])
                  && page.Settings.Single(setting => setting.Key == EditorSettingsCatalog.PHOTOS_DEFAULT) is var row
                  && EditorSettingsCatalog.ShowsRegistered(row) == PhotosDefaultApp.Registered()
                  && (!photosWas || page.IsRowShown(EditorSettingsCatalog.PHOTOS_DEFAULT))
                : page.Settings.All(setting => setting.Key != EditorSettingsCatalog.PHOTOS_DEFAULT)));
        test.Run(() => SettingsPage!.Enter("module_photos", Values.Bool(false)));
        test.Wait();
        test.Check("modules: switching module_photos off hides Hex · Photos' rows", () =>
            !settings.ModulePhotos && SettingsPage is { } page && !page.IsRowShown("photos_fit") && !page.IsRowShown(EditorSettingsCatalog.PHOTOS_PERSISTENT)
            && !page.IsRowShown(EditorSettingsCatalog.PHOTOS_DEFAULT)
            && !page.SectionsShown.Contains(EditorSettingsCatalog.PHOTOS));
        test.Run(() => SettingsPage!.Enter("module_photos", Values.Bool(true)));
        test.Wait();
        test.Check("modules: and on again brings them back", () =>
            settings.ModulePhotos && SettingsPage is { } page && page.IsRowShown("photos_fit") && page.NoteShown("module_photos") is null
            && HexModules.IsEnabled(HexModuleId.Photos));
        test.Run(() => SettingsPage!.OnButton?.Invoke(EditorSettingsCatalog.PHOTOS_PERSISTENT, 0));
        test.Settle(0.5f);
        test.Check("modules: Keep Hex Photos ready's button goes to the persistent process in Hex · Startup", () =>
            SettingsPage is { } page && page.KeyWithKeyboard == "persistent_process");
        test.Run(() => SettingsPage!.Enter("module_photos", Values.Bool(photosWas)));
        test.Wait();

        // 9. Requirements are offered on enable and dependent disables need confirmation.
        test.Run(() => SettingsPage!.Find("@id:module_graphics"));
        test.Wait();
        test.Check("modules: Graphics names Notebooks as a dependent", () =>
            SettingsPage?.StatusShown("module_graphics") == Said("modules.needed_by", ("names", "Notebooks")));
        test.Run(() => SettingsPage!.Enter("module_graphics", Values.Bool(false)));
        test.Wait();
        test.Check("modules: turning off Graphics asks before changing either switch", () =>
            chrome.Dialog?.Buttons.Any(button => button.Label == Said("modules.disable_dependents_confirm")) == true
            && settings.ModuleEnabled(HexModuleId.Graphics) && settings.ModuleNotebooks);
        test.Run(() => chrome.Dialog?.Cancel());
        test.Wait();
        test.Check("modules: cancelling keeps both switches on", () =>
            settings.ModuleEnabled(HexModuleId.Graphics) && settings.ModuleNotebooks);
        test.Run(() => SettingsPage!.Enter("module_graphics", Values.Bool(false)));
        test.Wait();
        test.Run(() => chrome.Dialog?.Buttons.FirstOrDefault(button =>
            button.Label == Said("modules.disable_dependents_confirm"))?.OnPressed?.Invoke());
        test.Wait();
        test.Check("modules: confirmed disable cascades and both changes wait for restart", () =>
            !settings.ModuleEnabled(HexModuleId.Graphics) && !settings.ModuleNotebooks
            && HexModules.IsEnabled(HexModuleId.Graphics) && HexModules.IsEnabled(HexModuleId.Notebooks)
            && ModulesRestartPanel is { PendingCount: 2 });
        test.Run(() => SettingsPage!.Find("@id:module_notebooks"));
        test.Wait();
        test.Run(() => SettingsPage!.Enter("module_notebooks", Values.Bool(true)));
        test.Wait();
        test.Check("modules: turning on Notebooks enables Graphics and describes the cascade", () =>
            settings.ModuleEnabled(HexModuleId.Graphics) && settings.ModuleNotebooks
            && SettingsPage?.StatusShown("module_notebooks") == Said("modules.also_on", ("names", "Graphics"))
            && !ModuleRestartButtonVisible);

        // 10. Restore editor state cleanly
        test.Run(() =>
        {
            CloseSettings();
            ShowFace(HexFace.Dawn);
        });
        OnCode(test, dataFile);
        test.Wait();
        test.Check("modules: restoring all module flags leaves HexModules and the editor clean", () =>
            modules.All(module => HexModules.IsEnabled(module.Id) == module.DefaultEnabled)
            && Face == HexFace.Dawn
            && SettingsWindow is null
            && !stage.Enabled);
    }
}
