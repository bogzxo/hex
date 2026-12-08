using System.Numerics;

using Hex.Core;

using Horizon.HIDL.Runtime;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Shell;

internal interface IHexLookOwner
{
    HexSettings ReadSettings();
    string TerminalTheme { get; }
    HexAppearanceEnvironment AppearanceEnvironment { get; }
    void Keep(HexSettings settings, string? terminalTheme, bool apply);
    void Keep(HexSettings settings, HexLook? legacyLook) =>
        Keep(settings, legacyLook is null ? null : HexLooks.TerminalTheme(legacyLook), apply: legacyLook is not null);
    void PresetApplied(string name, Action undo);
}

/// <summary>Applies, saves and manages appearance presets in Dawn and Dusk.</summary>
internal sealed class HexLookPicker : StackPanel
{
    private readonly IHexLookOwner owner;
    private readonly PresetGrid chips;
    private readonly Label contrast;
    private readonly Button contrastAction, update, delete;
    private List<HexLook> presets = [];
    private string? current;
    private string? last;

    internal static List<HexLook> Available(IHexLookOwner owner) => HexPresets.All(owner.ReadSettings(), OperatingSystem.IsWindows());

    internal static bool IsUnavailable(HexLook preset, IHexLookOwner owner) =>
        preset.BuiltIn && preset.Name == HexPresets.WindowsAcrylic && !SettingsPageTexts.CanUseAcrylic(owner.AppearanceEnvironment);

    public static HexLookPicker AddTo(SettingsWindow view, IHexLookOwner owner)
    {
        var picker = new HexLookPicker(view.Page, owner);
        view.SetPanel(EditorSettingsCatalog.LOOKS, picker);
        var changed = view.Page.OnChanged;
        view.Page.OnChanged = (key, value) =>
        {
            changed?.Invoke(key, value);
            picker.Refresh();
        };
        var reset = view.Page.OnReset;
        view.Page.OnReset = key =>
        {
            reset?.Invoke(key);
            picker.Refresh();
        };
        return picker;
    }

    public static void Pick(IHexLookOwner owner, HexLook preset, HexLookPicker? shown)
    {
        HexSettings settings = owner.ReadSettings();
        string? terminalBefore = owner.TerminalTheme;
        string before = settings.Preset;
        var valuesBefore = new Dictionary<string, IRuntimeValue>(StringComparer.Ordinal);
        var applicable = new Dictionary<string, IRuntimeValue>(preset.Values, StringComparer.Ordinal);
        foreach (var (key, value) in preset.Values)
        {
            if (!HexPresets.Allows(key) || UserChoice(settings, key) is not { } previous)
                continue;

            valuesBefore.Add(key, previous);
            if (settings.IsOverridden(key))
            {
                settings.SetUser(key, value);
                applicable.Remove(key);
            }
        }

        string? terminal = HexPresets.Apply(preset with { Values = applicable }, settings);
        var applied = valuesBefore.Keys.ToDictionary(key => key, key => UserChoice(settings, key), StringComparer.Ordinal);
        owner.Keep(settings, terminal, apply: true);
        shown?.Refresh();
        owner.PresetApplied(preset.Name, () =>
        {
            HexSettings now = owner.ReadSettings();
            // If a control was edited after the preset, keep that newer choice.
            foreach (var (key, value) in valuesBefore)
                if (SettingValues.Same(UserChoice(now, key), applied[key]))
                {
                    if (now.IsOverridden(key))
                        now.SetUser(key, value);
                    else
                        now.TryApply(key, value);
                }
            if (now.Preset == preset.Name)
                now.Preset = before;
            owner.Keep(now, terminal is not null && owner.TerminalTheme == terminal ? terminalBefore : null, apply: true);
            shown?.Refresh();
        });
    }

    private static IRuntimeValue? UserChoice(HexSettings settings, string key) =>
        settings.IsOverridden(key) ? settings.UserValue(key) : settings.ValueOf(key);

    private HexLookPicker(SettingsPage page, IHexLookOwner owner)
    {
        this.owner = owner;
        Spacing = 8;
        Padding = new UIEdges(12, 4, 12, 10);
        Anchor = Origin.TopLeft;
        Pivot = Origin.TopLeft;
        contrast = Add(new Label
        {
            Align = Origin.Left,
            Anchor = Origin.Left,
            Pivot = Origin.Left,
            Wrap = true
        });
        contrastAction = Add(new Button
        {
            Style = "button_flat",
            Align = Origin.Left,
            Anchor = Origin.Left,
            Pivot = Origin.Left,
            Animated = false
        });
        chips = Add(new PresetGrid(page) { Anchor = Origin.Left, Pivot = Origin.Left, Spacing = 6 });
        var actions = Add(new PresetGrid(page) { Anchor = Origin.Left, Pivot = Origin.Left, Spacing = 6 });
        actions.Add(new Button { Label = SettingsPageTexts.Appearance("preset_save"), Animated = false, OnPressed = AskName });
        update = actions.Add(new Button { Label = SettingsPageTexts.Appearance("preset_update"), Animated = false, OnPressed = UpdatePicked });
        delete = actions.Add(new Button { Label = SettingsPageTexts.Appearance("preset_delete"), Animated = false, OnPressed = AskDelete });
        Refresh();
    }

    public void Refresh()
    {
        HexSettings settings = owner.ReadSettings();
        List<HexLook> next = HexPresets.All(settings, OperatingSystem.IsWindows());
        if (!next.Select(preset => preset.Name).SequenceEqual(presets.Select(preset => preset.Name)))
        {
            foreach (UIComponent child in chips.Children.ToArray())
                chips.Remove(child);
            foreach (HexLook preset in next)
            {
                string name = preset.Name;
                chips.Add(new PresetChip(this, name)
                {
                    Label = name,
                    Animated = false,
                    OnPressed = () =>
                    {
                        if (presets.Find(item => item.Name == name) is { } picked)
                            Pick(owner, picked, this);
                    }
                });
            }
        }

        presets = next;
        current = HexPresets.Current(settings, owner.TerminalTheme, OperatingSystem.IsWindows())?.Name;
        last = presets.Find(preset => !preset.BuiltIn && preset.Name == settings.Preset)?.Name;
        update.Visible = last is not null && current != last;
        delete.Visible = last is not null;
        HexAppearanceEnvironment environment = owner.AppearanceEnvironment;
        contrast.Text = SettingsPageTexts.ContrastText(environment.Windows, banner: true);
        contrast.Visible = environment.Contrast;
        var target = environment.Contrast ? SettingsPageTexts.ContrastLink(environment.Windows, OperatingSystem.IsMacOS()) : null;
        contrastAction.Visible = target.HasValue;
        if (target is { } link)
        {
            contrastAction.Label = SettingsPageTexts.Appearance(link.Label);
            contrastAction.OnPressed = () => SettingsPageTexts.OpenSystemSettings(link.Uri);
        }
        foreach (PresetChip chip in chips.Children.OfType<PresetChip>())
        {
            HexLook preset = presets.First(item => item.Name == chip.Name);
            chip.Selected = chip.Name == current;
            chip.Enabled = !IsUnavailable(preset, owner);
            chip.Tooltip = !chip.Enabled ? SettingsPageTexts.Appearance("acrylic_unsupported")
                : preset.Name == HexLooks.VISUAL_STUDIO && preset.BuiltIn ? SettingsPageTexts.Appearance("preset_visual_studio") : preset.Name;
        }
    }

    protected override Vector2 Measure(UISkin skin)
    {
        contrast.Size = new Vector2(chips.AvailableWidth, 0);
        return base.Measure(skin);
    }

    private void AskName()
    {
        if (Module is not { } module)
            return;

        string stem = SettingsPageTexts.Appearance("preset_my");
        string name = stem;
        for (int i = 2; presets.Any(preset => preset.Name.Equals(name, StringComparison.OrdinalIgnoreCase)); i++)
            name = $"{stem} {i}";

        TextBox box = null!;
        bool TrySave(string entered)
        {
            HexSettings settings = owner.ReadSettings();
            string trimmed = entered.Trim();
            if (presets.Any(preset => preset.Name.Equals(trimmed, StringComparison.OrdinalIgnoreCase)) ||
                !HexPresets.Save(settings, trimmed, owner.TerminalTheme))
                return false;

            owner.Keep(settings, null, apply: false);
            Refresh();
            return true;
        }

        UIDialog dialog = UIDialog.Show(module, SettingsPageTexts.Appearance("preset_save_title"), SettingsPageTexts.Appearance("preset_save_help"),
            new DialogChoice(SettingsPageTexts.Appearance("preset_save_confirm"), Validate: () => TrySave(box.Text)),
            new DialogChoice(HexText.Get("looks.cancel")));
        box = dialog.Body.Add(new TextBox { Text = name, Size = new Vector2(280, 30), MaxLength = 40 });
        box.OnSubmitted = entered => { if (TrySave(entered)) dialog.Close(); };
        box.SelectAll();
        box.Focus();
    }

    private void UpdatePicked()
    {
        HexSettings settings = owner.ReadSettings();
        if (last is { } name && HexPresets.Save(settings, name, owner.TerminalTheme))
            owner.Keep(settings, null, apply: false);
        Refresh();
    }

    private void AskDelete()
    {
        if (Module is not { } module || last is not { } name)
            return;

        UIDialog.Show(module, SettingsPageTexts.Appearance("preset_delete_title", ("name", name)), SettingsPageTexts.Appearance("preset_delete_help"),
            new DialogChoice(SettingsPageTexts.Appearance("preset_delete"), () =>
            {
                HexSettings settings = owner.ReadSettings();
                if (HexLooks.Delete(settings, name))
                    owner.Keep(settings, null, apply: false);
                Refresh();
            }),
            new DialogChoice(HexText.Get("looks.cancel")));
    }

    private sealed class PresetGrid(SettingsPage page) : GridPanel
    {
        public float AvailableWidth => Math.Max(100, (page.RowWidthNow > 0 ? page.RowWidthNow : 520) - 24);

        protected override Vector2 Measure(UISkin skin)
        {
            float width = AvailableWidth;
            float preferred = 164 * page.ZoomNow;
            Columns = Math.Max(1, (int)((width + Spacing) / (preferred + Spacing)));
            float cell = Math.Min(preferred, (width - Spacing * (Columns - 1)) / Columns);
            foreach (Button button in Children.OfType<Button>())
            {
                button.Size = new Vector2(cell, 30 * page.ZoomNow);
                button.LabelScale = skin.TextScale * page.ZoomNow;
            }
            return base.Measure(skin);
        }
    }

    private sealed class PresetChip(HexLookPicker picker, string name) : Button
    {
        public string Name => name;

        protected override void Paint(UIDrawList list)
        {
            base.Paint(list);
            HexLook? preset = picker.presets.Find(item => item.Name == name);
            if (preset is null)
                return;

            string theme = preset.Values.GetValueOrDefault("theme") is StringValue choice ? choice.Value : picker.owner.ReadSettings().Theme;
            bool light = preset.Values.GetValueOrDefault("theme_mode") is StringValue { Value: "light" };
            Vector4 accent = ThemeCards.Palette(theme, light, list.Skin.Palette).Accent;
            float stripe = 3;
            list.BeginPart(3);
            list.Rect(new UIRect(Bounds.Min + new Vector2(0, 3), new Vector2(Bounds.Min.X + stripe, Bounds.Max.Y - 3)), accent);
        }
    }
}
