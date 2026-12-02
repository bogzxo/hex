using System.Numerics;
using System.Text;

using Hex.Core;
using Hex.Shell;

using Horizon.Core.Platform;
using Horizon.Input;
using Horizon.Logging;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    private const string WHATS_CHANGED_SEEN = "whats_changed_seen.txt";
    private readonly Dictionary<string, MenuItem> releaseCommands = new(StringComparer.Ordinal);
    private HexWhatsChanged.Release[]? whatsChangedReleases;
    private ReleaseWindow? whatsChangedWindow;
    private bool whatsChangedStartupPending;

    private static string ReleasePlatform =>
        OperatingSystem.IsWindows() ? "windows" : OperatingSystem.IsMacOS() ? "macos" : "linux";

    private MenuItem? ReleaseCommand(string id) => releaseCommands.GetValueOrDefault(id) ?? FindCommandByTextKey(id);

    private HexWhatsChanged.Release? CurrentRelease()
    {
        if (whatsChangedReleases is null)
        {
            try
            {
                whatsChangedReleases = HexWhatsChanged.Read(Path.Combine(HexHost.ProgramFolder, HexWhatsChanged.Asset));
            }
            catch (Exception e)
            {
                Log.Warning($"[Hex] What's Changed: {e.Message}");
                whatsChangedReleases = [];
            }
        }

        return whatsChangedReleases.FirstOrDefault(release => release.Version == HexVersion.Number);
    }

    private void MaybeShowWhatsChanged()
    {
        if (Face != HexFace.Dawn || options.SelfTest || options.SuppressWhatsChanged || options.Fresh
            || options.Exit || options.Check.Length > 0 || options.Console is not null)
            return;

        whatsChangedStartupPending = true;
    }

    private void CheckWhatsChangedVersion(string path)
    {
        try
        {
            string? seen = File.Exists(path) ? File.ReadAllText(path) : null;
            var decision = HexWhatsChanged.Decide(HexVersion.Number, seen, settings.WhatsChangedOnUpdate, hasRelease: true);
            if (decision.Show && CurrentRelease() is { } release)
            {
                bool openingDocument = options.Files is { Length: > 0 } || options.Open is not null
                    || options.Folder is not null || options.WorkspaceFile is not null;
                ShowWhatsChanged(release, modal: !openingDocument);
            }

            if (decision.Remember)
            {
                Directory.CreateDirectory(Path.GetDirectoryName(path)!);
                DocumentFile.Write(path, HexVersion.Number, new UTF8Encoding(false));
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            Log.Warning($"[Hex] Couldn't keep the What's Changed version: {e.Message}");
        }
    }

    private void ShowWhatsChanged() => ShowWhatsChanged(CurrentRelease(), modal: true);

    private void ShowWhatsChanged(HexWhatsChanged.Release? release, bool modal)
    {
        if (whatsChangedWindow is { Visible: true, Leaving: false } open)
        {
            open.BringToFront();
            open.CloseButton?.Focus();
            return;
        }

        var window = new ReleaseWindow(Said("whats_changed.title", ("version", HexVersion.Number)), release)
        {
            Modal = modal,
            ResizeGrip = false,
            Animated = !ReadAppearanceEnvironment().ReduceMotion,
            Icon = "history"
        };
        window.OnClosed = () =>
        {
            window.Parent?.Remove(window);
            if (whatsChangedWindow == window)
                whatsChangedWindow = null;
        };
        whatsChangedWindow = window;
        chrome.Root.Add(window);
        LayoutWhatsChanged(window);
        window.CloseButton?.Focus();
    }

    private void UpdateWhatsChanged()
    {
        if (whatsChangedStartupPending && !HasDialog(compositor) && !HasDialog(stage)
            && !chrome.Root.Children.OfType<WindowPanel>().Any(window => window.Visible && window.Modal))
        {
            whatsChangedStartupPending = false;
            if (Face == HexFace.Dawn)
                CheckWhatsChangedVersion(HexFiles.Kept(WHATS_CHANGED_SEEN));
        }

        if (whatsChangedWindow is not { Visible: true, Leaving: false } open)
            return;

        LayoutWhatsChanged(open);
        if (open.Scroll is not { } scroll || scroll.Bounds.Height <= 0.0f)
            return;

        if (open.RestoreScroll is { } offset)
        {
            scroll.Offset = offset;
            open.RestoreScroll = null;
        }

        if (open.LastFocus != compositor.Focus)
        {
            open.LastFocus = compositor.Focus;
            if (open.LastFocus is { } focus && open.ScrollActions.Contains(focus))
                scroll.ScrollIntoView(focus);
        }
    }

    private bool WhatsChangedTakesKeys()
    {
        if (whatsChangedWindow is not { Visible: true, Leaving: false } open)
            return false;

        if (compositor.Focus is not { } focus || !open.Holds(focus))
            return open.Modal;

        var keys = Engine.Input.Keyboard;
        if (!compositor.KeysToPopup && !keys.Primary && !keys.Alt && !keys.Shift && open.Scroll is { } scroll)
        {
            if (keys.WasPressed(Key.Up))
                scroll.ScrollTo(scroll.OffsetGoal - scroll.WheelStep);
            if (keys.WasPressed(Key.Down))
                scroll.ScrollTo(scroll.OffsetGoal + scroll.WheelStep);
        }

        return true;
    }

    private void RefreshWhatsChangedShortcuts()
    {
        if (whatsChangedWindow is { } open)
            open.Layout = null;
    }

    private void LayoutWhatsChanged(ReleaseWindow window)
    {
        if (compositor.Skin is not { } skin)
            return;

        Vector2 room = chrome.Root.Bounds.Size;
        if (room.X <= 0.0f || room.Y <= 0.0f)
            room = new Vector2(680, 640);

        float gap = skin.Spacing;
        Vector2 size = Vector2.Min(new Vector2(680, 668), room - new Vector2(gap * 2));
        size = Vector2.Max(size, new Vector2(120, 100));
        var environment = ReadAppearanceEnvironment();
        var layout = new ReleaseLayout(size, skin, HexWhatsChanged.CanTryAcrylic(environment), settings.Material,
            MaterialWorkspace(), settings.WhatsChangedOnUpdate);
        if (window.Layout == layout)
            return;

        if (layout.Material != "acrylic" || layout.Workspace != window.MaterialBefore?.Workspace)
            window.MaterialBefore = null;

        window.Layout = layout;
        window.Size = size;
        window.Animated = !environment.ReduceMotion;
        DressWindow(window);

        string? focusName = compositor.Focus is { } focus && window.Holds(focus)
            ? window.Actions.FirstOrDefault(action => action.Value == focus).Key : null;
        window.RestoreScroll = window.Scroll?.Offset;
        window.ScrollActions.Clear();
        window.Actions.Clear();
        if (window.Surface is { } old)
            window.Remove(old);
        var surface = window.Surface = window.Add(new Panel { Fill = UIFill.Both });
        float inset = gap * 2;
        float width = MathF.Max(60, size.X - inset * 2);
        float line = MathF.Ceiling(skin.Font.LineHeight * skin.TextScale);
        float buttonHeight = line + skin.ButtonPadding.Total.Y;

        // Stack the footer as space runs out, keeping its controls in reading and tab order.
        string notes = Said("whats_changed.notes"), updates = Said("whats_changed.after_updates"), close = Said("whats_changed.close");
        float notesWidth = ButtonWidth(notes, skin), closeWidth = ButtonWidth(close, skin);
        float switchWidth = skin.ToggleSize + gap + skin.Font.Measure(updates, skin.TextScale).X;
        bool inline = notesWidth + switchWidth + closeWidth + gap * 2 <= width;
        bool pair = switchWidth + closeWidth + gap <= width;
        int footerLines = inline ? 1 : pair ? 2 : 3;
        float footerHeight = buttonHeight * footerLines + gap * (footerLines - 1);
        float scrollHeight = MathF.Max(line, size.Y - window.TitleHeight - footerHeight - gap * 4);

        var scroll = window.Scroll = surface.Add(new ScrollPanel
        {
            Size = new Vector2(width, scrollHeight),
            Anchor = Origin.Top, Pivot = Origin.Top, Position = new Vector2(0, -gap)
        });
        window.WheelTarget = scroll;
        float contentWidth = MathF.Max(60, width - gap);
        var body = scroll.Add(new StackPanel
        {
            Size = new Vector2(contentWidth, 0), Anchor = Origin.TopLeft, Pivot = Origin.TopLeft
        });
        if (window.Release is { } release)
        {
            body.Add(ReleaseText(release.Codename, contentWidth, dim: true));
            body.Add(ReleaseText(Said(release.Headline), contentWidth));
            AddReleaseEntries(window, body, release.Highlights, compact: false, environment, skin, contentWidth);
            if (release.Also.Any(entry => entry.IsVisible(ReleasePlatform, environment)))
            {
                body.Add(ReleaseText(Said("whats_changed.also"), contentWidth, bold: true));
                AddReleaseEntries(window, body, release.Also, compact: true, environment, skin, contentWidth);
            }
        }
        else
        {
            body.Add(ReleaseText(Said("whats_changed.no_summary"), contentWidth));
        }

        var footer = surface.Add(new StackPanel
        {
            Size = new Vector2(width, 0), Anchor = Origin.Bottom, Pivot = Origin.Bottom, Position = new Vector2(0, gap)
        });
        StackPanel row = AddReleaseFooterRow(footer, width);
        var notesButton = row.Add(WelcomeLink(notes, () => { window.Close(); ShowChangelog(); }));
        window.Actions.Add("release-notes", notesButton);
        notesButton.Size = new Vector2(notesWidth, buttonHeight);
        if (!inline)
            row = AddReleaseFooterRow(footer, width);

        var toggle = row.Add(new ToggleButton(updates, settings.WhatsChangedOnUpdate)
        {
            Style = "switch", Size = new Vector2(switchWidth, buttonHeight)
        });
        window.Actions.Add("release-after-updates", toggle);
        toggle.OnPressed = () => SetSettingFlag(HexWhatsChanged.Setting, toggle.State);

        if (!pair)
            row = AddReleaseFooterRow(footer, width);
        else
        {
            float spare = width - closeWidth - switchWidth - gap * 2 - (inline ? notesWidth + gap : 0);
            if (spare > 0)
                row.Add(new Spacer { Size = new Vector2(spare, 0) });
        }

        var closeButton = window.CloseButton = row.Add(new Button
        {
            Label = close, Size = new Vector2(closeWidth, buttonHeight), Primary = true, OnPressed = window.Close
        });
        window.Actions.Add("release-close", closeButton);
        if (focusName is not null)
            (window.Actions.GetValueOrDefault(focusName) ?? closeButton).Focus();
    }

    private static StackPanel AddReleaseFooterRow(StackPanel footer, float width) => footer.Add(new StackPanel
    {
        Direction = UIDirection.Horizontal, Size = new Vector2(width, 0)
    });

    private void AddReleaseEntries(ReleaseWindow window, StackPanel body, HexWhatsChanged.Entry[] entries,
        bool compact, HexAppearanceEnvironment environment, UISkin skin, float width)
    {
        float gap = skin.Spacing;
        foreach (var entry in entries)
        {
            if (!entry.IsVisible(ReleasePlatform, environment))
                continue;

            float pad = compact ? 0 : gap;
            float icon = entry.Icon.Length == 0 ? 0 : skin.Font.LineHeight * skin.TextScale + gap;
            MenuItem? command = entry.Shortcut is { } id ? ReleaseCommand(id) : null;
            string keys = command?.Shortcut ?? string.Empty;
            string shown = HexWhatsChanged.ShortcutText(command);
            float keyWidth = keys.Length == 0 ? 0 : MathF.Min(width - pad * 2 - icon,
                skin.Font.Measure(shown, skin.TextScale).X + gap * 6);
            bool keysBeside = width >= 455 && keyWidth > 0 && keyWidth < width * 0.42f;
            float words = width - pad * 2 - icon - (keysBeside ? keyWidth + gap : 0);
            var card = body.Add(new StackPanel
            {
                Direction = UIDirection.Horizontal, Padding = new UIEdges(pad), Size = new Vector2(width, 0),
                Radius = skin.CornerRadius, Outline = compact ? null : skin.BorderColor,
                Color = compact ? null : skin.PanelColor
            });
            if (icon > 0)
                card.Add(new Symbol(entry.Icon) { Size = new Vector2(icon - gap, icon - gap), Anchor = Origin.Top });

            var text = card.Add(new StackPanel { Size = new Vector2(words, 0), Spacing = gap * 0.4f, Anchor = Origin.Top });
            text.Add(ReleaseText(Said(entry.Title), words, bold: !compact));
            bool acrylic = entry.Action?.Kind == HexWhatsChanged.ActionKind.Acrylic;
            bool alreadyOn = acrylic && settings.Material == "acrylic" && window.MaterialBefore is null;
            if (entry.Detail is { } detail)
                text.Add(ReleaseText(Said(alreadyOn ? "whats_changed.acrylic_on" : detail), words, dim: true));

            if (keys.Length > 0)
            {
                var hint = new ReleaseKeys(keys) { Size = new Vector2(keyWidth, 0), Anchor = keysBeside ? Origin.Top : Origin.TopLeft };
                (keysBeside ? card : text).Add(hint);
            }

            if (entry.Action is { } action && !alreadyOn)
                AddReleaseLink(window, text, action, action.Kind == HexWhatsChanged.ActionKind.Acrylic && window.MaterialBefore is not null
                    ? "whats_changed.undo" : action.Label, skin, words);
            if (entry.Secondary is { } secondary)
                AddReleaseLink(window, text, secondary, secondary.Label, skin, words);
        }
    }

    private void AddReleaseLink(ReleaseWindow window, StackPanel text, HexWhatsChanged.Link link, string labelKey, UISkin skin, float width)
    {
        string label = Said(labelKey);
        var button = text.Add(WelcomeLink(label, () => FollowReleaseLink(window, link)));
        window.Actions.Add(link.Label, button);
        button.Size = new Vector2(MathF.Min(width, ButtonWidth(label, skin)), 0);
        window.ScrollActions.Add(button);
    }

    private void FollowReleaseLink(ReleaseWindow window, HexWhatsChanged.Link link)
    {
        switch (link.Kind)
        {
            case HexWhatsChanged.ActionKind.Acrylic:
                ToggleReleaseAcrylic(window);
                break;
            case HexWhatsChanged.ActionKind.Settings:
                window.Close();
                OpenSettings(link.Target);
                break;
            case HexWhatsChanged.ActionKind.Command:
                if (ReleaseCommand(link.Target) is { OnPicked: { } run } command
                    && command.IsEnabled?.Invoke() != false && command.IsVisible?.Invoke() != false)
                {
                    window.Close();
                    run();
                }
                break;
        }
    }

    private string? MaterialWorkspace() => settings.IsOverridden("material") ? settings.WorkspacePath : null;

    private void ToggleReleaseAcrylic(ReleaseWindow window)
    {
        var source = new EditorSource(this);
        if (window.MaterialBefore is { } before)
        {
            if (string.Equals(before.Workspace, MaterialWorkspace(), PlatformPaths.Comparison) && settings.Material == "acrylic")
                source.SetEffectiveMaterial(before.Value);
            window.MaterialBefore = null;
        }
        else if (settings.Material != "acrylic" && HexWhatsChanged.CanTryAcrylic(ReadAppearanceEnvironment()))
        {
            window.MaterialBefore = (settings.Material, MaterialWorkspace());
            source.SetEffectiveMaterial("acrylic");
        }

        window.Layout = null;
        RefreshAppearanceSettings();
        lookPicker?.Refresh();
    }

    private static float ButtonWidth(string label, UISkin skin) =>
        MathF.Ceiling(skin.Font.Measure(label, skin.TextScale).X + skin.ButtonPadding.Total.X);

    private static Label ReleaseText(string text, float width, bool dim = false, bool bold = false) => new()
    {
        Text = bold ? $"[b]{text}[/b]" : text, Size = new Vector2(width, 0),
        Align = Origin.TopLeft, Anchor = Origin.TopLeft, Wrap = true, Dim = dim
    };

    private sealed record ReleaseLayout(Vector2 Size, UISkin Skin, bool AcrylicAvailable, string Material, string? Workspace, bool OnUpdate);

    private sealed class ReleaseWindow(string title, HexWhatsChanged.Release? release) : WindowPanel(title)
    {
        public HexWhatsChanged.Release? Release { get; } = release;
        public ReleaseLayout? Layout;
        public Panel? Surface;
        public ScrollPanel? Scroll;
        public Button? CloseButton;
        public readonly List<UIComponent> ScrollActions = [];
        public readonly Dictionary<string, UIComponent> Actions = new(StringComparer.Ordinal);
        public UIComponent? LastFocus;
        public float? RestoreScroll;
        public (string Value, string? Workspace)? MaterialBefore;

        protected override void OnTextInput(char character)
        {
            if (character == UIKeyboard.ENTER)
                Close();
        }
    }

    // A non-interactive row uses the same keycap renderer and platform formatting as the command palette.
    private sealed class ReleaseKeys : ListBox
    {
        public string Keys { get; }

        public ReleaseKeys(string keys) : base(keys)
        {
            Keys = keys;
            Plain = true;
            Rows = 1;
            Index = -1;
            Columns = _ => (string.Empty, string.Empty, Keys);
        }

        protected override bool HitTestVisible => false;
        protected override bool Navigable => false;
    }
}
