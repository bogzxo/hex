using Hex.Shell;

using Horizon.HIDL.Runtime;
using Horizon.Input;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private void TestWhatsChanged(HexPointerScript test)
    {
        const string acrylicAction = "whats_changed.v370.acrylic_action";
        const string acrylicSettings = "whats_changed.v370.acrylic_settings";
        string reboundPanel = UIKeys.Write(Key.F11, control: true, shift: true, alt: true);
        string command = Said("commands.whats_changed");
        string marker = Path.Combine(testFolder, "whats-changed-seen.txt");
        string previousBinding = string.Empty, originalPreset = string.Empty, originalMaterial = string.Empty;
        string originalTerminal = string.Empty;
        HexFace originalFace = HexFace.Dawn;
        Dictionary<string, IRuntimeValue> originalLook = [], beforeAcrylic = [];
        float originalScale = 1.0f;
        bool originalOn = true, acrylicAvailable = false;
        IEnumerable<UIComponent> SheetParts() => whatsChangedWindow is { } window ? Descendants(window) : [];
        IEnumerable<string> SheetKeys() => SheetParts().OfType<ReleaseKeys>().Select(hint => hint.Keys);
        UIComponent? Action(string id) => whatsChangedWindow?.Actions.GetValueOrDefault(id);
        bool SheetOpen() => whatsChangedWindow is { Visible: true, Leaving: false };
        void Escape() => Engine.Input.Keyboard.Tap([Key.Escape]);

        test.Run(() =>
        {
            originalFace = Face;
            ShowFace(HexFace.Dawn);
            originalPreset = settings.Preset;
            originalMaterial = settings.Material;
            originalTerminal = terminals.Settings.ThemeChoice;
            originalLook = HexLooks.Capture(settings, originalTerminal);
            originalScale = compositor.Scale;
            originalOn = settings.WhatsChangedOnUpdate;
            previousBinding = releaseCommands[HexWhatsChanged.PanelCommand].Shortcut;
            new EditorSource(this).SetEffectiveMaterial("solid");
            acrylicAvailable = HexWhatsChanged.CanTryAcrylic(ReadAppearanceEnvironment());
        });
        // Help moves into the folded end of the bar in a narrow window.
        test.Click(() => chrome.ToWorld((menu.TitleBounds("Help") is { IsEmpty: false } help ? help : menu.FoldedBounds).Center));
        Through(test, () => menu.OpenMenu, label => menu.ItemBounds(label), () => command);
        test.Click(() => chrome.ToWorld(menu.ItemBounds(command).Center));
        test.Settle(0.25f);
        test.Check("whats-changed: Help opens the centred sheet, Close has the keyboard", () =>
            whatsChangedWindow is { Visible: true, CloseButton: { } close } window
            && compositor.Focus == close && window.Bounds.Center == chrome.Root.Bounds.Center);
        test.Check("whats-changed: the palette offers the same command", () =>
            PaletteChoices().Any(choice => choice.Text == command));
        test.Check("whats-changed: the release has its cards and every command is registered in Dawn", () =>
            CurrentRelease() is { } release && release.CommandIds.All(id => ReleaseCommand(id) is { } item
                && Commands().Any(command => command.Item == item))
            && release.Highlights.Where(entry => entry.IsVisible(ReleasePlatform, ReadAppearanceEnvironment()))
                .All(entry => SheetParts().OfType<Label>().Any(label => label.Text.Contains(Said(entry.Title), StringComparison.Ordinal))));
        test.Check("whats-changed: keycaps match the live keymap", () =>
            SheetKeys().SequenceEqual(CurrentRelease()!.Highlights.Where(entry => entry.Shortcut is not null)
                .Select(entry => releaseCommands[entry.Shortcut!].Shortcut).Where(shortcut => shortcut.Length > 0)));

        test.Run(() => Rebind(releaseCommands[HexWhatsChanged.PanelCommand].Label, reboundPanel, keepOthers: true));
        test.Wait();
        test.Check("whats-changed: rebinding the panel command updates the open sheet", () =>
            SheetKeys().Contains(releaseCommands[HexWhatsChanged.PanelCommand].Shortcut)
            && HexWhatsChanged.ShortcutText(releaseCommands[HexWhatsChanged.PanelCommand]) == UIShortcutText.Shown(reboundPanel));
        test.Run(() => Rebind(releaseCommands[HexWhatsChanged.PanelCommand].Label, previousBinding, keepOthers: true));

        test.Run(() => Engine.Input.Keyboard.Tap([Key.Tab]));
        test.Wait();
        test.Check("whats-changed: Tab walks from Close to the first named action with a focus ring", () =>
            Action("whats_changed.v370.photos_action") is Button { Label.Length: > 0 } first
            && compositor.Focus == first && compositor.FocusVisible);

        test.Run(() => Engine.Input.Keyboard.Tap([Key.Down]));
        test.Wait();
        test.Check("whats-changed: Down scrolls the cards when there is overflow", () =>
            whatsChangedWindow?.Scroll is { } scroll && (scroll.MaxOffset <= 0 || scroll.OffsetGoal > 0));
        test.Run(() => Engine.Input.Keyboard.Tap([Key.Up]));
        test.Wait();
        test.Check("whats-changed: Up scrolls back to the first card", () => whatsChangedWindow?.Scroll?.OffsetGoal == 0);

        test.Check("whats-changed: Acrylic is only offered on supported Windows", () =>
            (Action(acrylicAction) is not null) == acrylicAvailable
            && (Action(acrylicSettings) is not null) == acrylicAvailable
            && (!acrylicAvailable || OperatingSystem.IsWindows()));
        test.Run(() =>
        {
            if (!acrylicAvailable)
                return;
            beforeAcrylic = HexLooks.Capture(settings, terminals.Settings.ThemeChoice);
            (Action(acrylicAction) as Button)?.OnPressed?.Invoke();
        });
        test.Wait();
        test.Check("whats-changed: Try Acrylic applies the setting and becomes Undo", () =>
            !acrylicAvailable || settings.Material == "acrylic"
                && Action(acrylicAction) is Button undo && undo.Label == Said("whats_changed.undo"));
        test.Run(() =>
        {
            if (acrylicAvailable)
                (Action(acrylicAction) as Button)?.OnPressed?.Invoke();
        });
        test.Wait();
        test.Check("whats-changed: Undo restores the exact appearance values", () =>
            !acrylicAvailable || beforeAcrylic.All(pair =>
                Equals(pair.Value, HexLooks.Get(settings, pair.Key, terminals.Settings.ThemeChoice))));

        test.Run(Escape);
        test.WaitFor(() => !SheetOpen(), 2.0f);
        test.Check("whats-changed: Esc closes it", () => !SheetOpen());

        test.Run(() =>
        {
            SetSettingFlag(HexWhatsChanged.Setting, true);
            File.WriteAllText(marker, "3.0.0");
            CheckWhatsChangedVersion(marker);
        });
        test.Wait();
        test.Check("whats-changed: an older marker opens it and records this version", () =>
            SheetOpen() && File.ReadAllText(marker) == HexVersion.Number);
        test.Run(() => UIKeyboard.Press(Key.Enter, false, false, false, false));
        test.WaitFor(() => !SheetOpen(), 2.0f);
        test.Check("whats-changed: Enter activates Close when the sheet opens", () => !SheetOpen());
        test.Run(() => CheckWhatsChangedVersion(marker));
        test.Check("whats-changed: the new marker suppresses a second open", () => !SheetOpen());

        foreach (HexLook look in HexLooks.BuiltIn)
        {
            foreach (float scale in (float[])[1.0f, 1.5f, 2.0f])
            {
                test.Run(() =>
                {
                    PickLook(look);
                    SetInterfaceSize(scale, remember: false);
                    ShowWhatsChanged();
                    Engine.WindowManager.RequestFrames();
                });
                test.Settle(0.35f);
                test.Check($"whats-changed: {look.Name} at {scale * 100:0}% fits the window", () =>
                    whatsChangedWindow is { Visible: true, Scroll: { Bounds.Height: > 0 } scroll, CloseButton: { } close } window
                    && window.Bounds.Min.X >= chrome.Root.Bounds.Min.X - 1 && window.Bounds.Max.X <= chrome.Root.Bounds.Max.X + 1
                    && window.Bounds.Min.Y >= chrome.Root.Bounds.Min.Y - 1 && window.Bounds.Max.Y <= chrome.Root.Bounds.Max.Y + 1
                    && close.Bounds.Max.Y <= scroll.Bounds.Min.Y + 1);
                test.Run(() =>
                {
                    if (System.Environment.GetEnvironmentVariable("HEX_SELFTEST_SHOTS") is { Length: > 0 } shots)
                        Engine.CaptureScreenshot(Path.Combine(shots, $"whats-changed-{look.Name.Replace(' ', '-').ToLowerInvariant()}-{scale * 100:0}.png"));
                });
                test.Settle(0.15f);
                test.Run(Escape);
                test.WaitFor(() => !SheetOpen(), 1.0f);
            }
        }

        test.Run(() =>
        {
            whatsChangedWindow?.Close();
            ShowFace(originalFace);
            HexLooks.Apply(new HexLook(originalPreset, originalLook), settings);
            settings.Preset = originalPreset;
            new EditorSource(this).SetEffectiveMaterial(originalMaterial);
            ((IHexLookOwner)this).Keep(settings, originalTerminal, apply: true);
            SetInterfaceSize(originalScale, remember: false);
            SetSettingFlag(HexWhatsChanged.Setting, originalOn);
            File.Delete(marker);
        });
    }
}
