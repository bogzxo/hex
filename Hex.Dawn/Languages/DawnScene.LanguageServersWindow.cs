using System.Globalization;
using System.Numerics;
using System.Text.Json.Nodes;

using Hex.Core;

using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Dawn;

/// <summary>The pages of the Language Servers window.</summary>
internal enum ServersPage { Overview, Language, All, Advanced }

// The Language Servers window (language_servers_window.hor). Down the left Overview, All languages and Advanced, then the
// workspace's own languages; on the right the page picked. Overview leads with where the workspace stands and a row for
// each of its languages with the one button that moves it on. A language's page has its Setup, the steps from what the
// machine needs to what the project needs, each with its command shown and a button that runs it, and its Settings,
// everything that's that language's. What the steps are and what their buttons do is HexLanguages.Setup's.
internal sealed partial class DawnScene
{
    private WindowPanel? serversWindow;
    private StackPanel? serversNav, serversPage;
    private ServersPage serversShown = ServersPage.Overview;
    private string? serversLanguage;
    private bool serversSettingsTab;
    private string serversFilter = string.Empty;
    private readonly HashSet<string> serversLogsOpen = new(StringComparer.Ordinal);
    private int serversVersion = -1;
    private float serversWidth;
    private long serversRebuiltAt;
    private bool serversDirty;

    // The display line leads, two and a half times the body
    private const float SERVERS_BODY = 0.135f, SERVERS_DISPLAY = 0.34f, SERVERS_TITLE = 0.24f, SERVERS_SMALL = 0.12f;
    private const float SERVERS_BUTTON_HEIGHT = 30.0f, SERVERS_NAV_WIDTH = 220.0f;

    /// <summary>The Language Servers window at a language (its Setup), or at Overview, brought to the front when it's up.</summary>
    internal void OpenLanguageServers(string? language = null, bool settings = false)
    {
        serversShown = language is null ? ServersPage.Overview : ServersPage.Language;
        serversLanguage = language;
        serversSettingsTab = settings;

        if (serversWindow is { } open)
        {
            open.BringToFront();
            serversDirty = true;
            return;
        }

        UILayout made = layout.Instantiate("language_servers_window.hor", chrome.Root);
        var window = made.Get<WindowPanel>("window");
        DressWindow(window);

        // No bigger than the settings window would open on this screen. At 200% on a small one the layout's size ran off
        // the edge, and the switches down the right of its rows with it
        Vector2 fits = Horizon.UI.Components.SettingsWindow.SizeFor(chrome.Root.Bounds.Size, Vector2.Zero, Horizon.UI.Components.SettingsWindow.ScaleIn(chrome));
        window.MinSize = Vector2.Min(window.MinSize, fits);
        window.Size = Vector2.Min(window.Size, fits);
        serversWindow = window;
        serversNav = made.Get<StackPanel>("servers_nav");
        serversPage = made.Get<StackPanel>("servers_page");
        window.OnClosed = () =>
        {
            window.Parent?.Remove(window);
            serversWindow = null;
            serversNav = null;
            serversPage = null;
        };

        // What's on the machine now, the PATH read again, the project looked at again
        languages.ProbeSetup();
        serversWidth = window.Size.X;
        FillLanguageServers();
        window.TakeKeyboard();
    }

    /// <summary>Every tick, the window made again when what it shows changed, or the window changed width.</summary>
    private void FollowLanguageServersWindow()
    {
        if (serversWindow is not { } window)
            return;

        if (MathF.Abs(window.Size.X - serversWidth) > 1.0f)
        {
            serversWidth = window.Size.X;
            serversDirty = true;
        }

        // A language's Settings is typed into, it's made again only when asked, every change would take the caret away
        bool typing = serversShown == ServersPage.Language && serversSettingsTab;
        if (languages.SetupVersion != serversVersion && !typing)
            serversDirty = true;

        // While a command goes its log and its bar move, a few times a second is enough. Only a command, the tools and
        // servers looked for say so with SetupVersion as each is found; on a busy machine the look took seconds and the
        // window was made again every 400 ms of it for nothing
        if (languages.SetupRunning && !typing && Environment.TickCount64 - serversRebuiltAt > 400)
            serversDirty = true;

        // A setting typed into goes in once the typing's stopped a moment, the way the settings take a text
        if (serversTyped is { } typed && Environment.TickCount64 - serversTypedAt > 600)
        {
            serversTyped = null;
            typed();
        }

        // Not while the pointer is held down. Made again between a press and its letting go, the button pressed was
        // gone from under the pointer and the click with it, the list's pages and a language's tabs taking two or three
        // clicks while the tools and servers were being looked for. What changed is shown once it's let go
        if (serversDirty && !compositor.Pointer.Down)
            FillLanguageServers();
    }

    private Action? serversTyped;
    private long serversTypedAt;

    // A setting being typed into, put in force a moment after the last key, the one before it dropped
    private void TypedSetting(Action commit)
    {
        serversTyped = commit;
        serversTypedAt = Environment.TickCount64;
    }

    private void FillLanguageServers()
    {
        if (serversNav is not { } nav || serversPage is not { } page)
            return;

        serversDirty = false;
        serversVersion = languages.SetupVersion;
        serversRebuiltAt = Environment.TickCount64;

        FillServersNav(nav);
        ClearPanelChildren(page);

        HexServerEntry? language = serversLanguage is { } name ? languages.ServerEntry(name) : null;
        switch (serversShown)
        {
            case ServersPage.Language when language is not null:
                FillLanguagePage(page, language);
                break;
            case ServersPage.All:
                FillAllLanguages(page);
                break;
            case ServersPage.Advanced:
                FillServersAdvanced(page);
                break;
            default:
                FillServersOverview(page);
                break;
        }
    }

    private static void ClearPanelChildren(UIComponent panel)
    {
        for (int i = panel.Children.Count - 1; i >= 0; i--)
            panel.Remove(panel.Children[i]);
    }

    // How wide the page's words go, the window less the list and the margins
    private float ServersPageWidth => MathF.Max(380.0f, (serversWindow?.Size.X ?? 1040.0f) - 252.0f - 52.0f);

    private void ShowServersPage(ServersPage page, string? language = null)
    {
        serversShown = page;
        serversLanguage = language;
        if (page != ServersPage.Language)
            serversSettingsTab = false;
        FillLanguageServers();
    }

    /* The list down the left */

    private void FillServersNav(StackPanel nav)
    {
        ClearPanelChildren(nav);

        nav.Add(NavButton(Said("server_window.overview"), "home", serversShown == ServersPage.Overview, () => ShowServersPage(ServersPage.Overview)));
        nav.Add(NavButton(Said("server_window.all"), "list-flat", serversShown == ServersPage.All, () => ShowServersPage(ServersPage.All)));
        nav.Add(NavButton(Said("server_window.advanced"), "settings", serversShown == ServersPage.Advanced, () => ShowServersPage(ServersPage.Advanced)));

        List<HexServerEntry> here = languages.WorkspaceEntries();
        if (here.Count > 0)
        {
            nav.Add(new Spacer { Size = new Vector2(SERVERS_NAV_WIDTH, 10.0f) });
            nav.Add(new Label { Text = Said("server_window.this_workspace"), Dim = true, TextScale = SERVERS_SMALL, Size = new Vector2(SERVERS_NAV_WIDTH, 22.0f), Align = Origin.Left, Anchor = Origin.Left, Pivot = Origin.Left });
            foreach (HexServerEntry entry in here)
                nav.Add(LanguageNavButton(entry));
        }

        // The language shown, from All languages, said too when it isn't the workspace's
        if (serversShown == ServersPage.Language && serversLanguage is { } shown && !ContainsEntryName(here, shown) && languages.ServerEntry(shown) is { } other)
        {
            nav.Add(new Spacer { Size = new Vector2(SERVERS_NAV_WIDTH, 10.0f) });
            nav.Add(LanguageNavButton(other));
        }
    }

    private static bool ContainsEntryName(List<HexServerEntry> entries, string name)
    {
        for (int i = 0; i < entries.Count; i++)
        {
            if (entries[i].Name == name)
                return true;
        }
        return false;
    }

    private Button LanguageNavButton(HexServerEntry entry)
    {
        List<SetupStep> steps = languages.SetupStepsFor(entry);
        int left = HexServerSetup.LeftOf(steps);
        var (icon, colour) = LanguageMark(steps);
        string label = left > 0 ? $"{languages.LanguageNameOf(entry)}  ({left})" : languages.LanguageNameOf(entry);
        var button = NavButton(label, icon, serversShown == ServersPage.Language && serversLanguage == entry.Name, () => ShowServersPage(ServersPage.Language, entry.Name));
        button.IconColor = colour;
        button.Tooltip = left > 0 ? Said("server_window.left", ("count", Count(left))) : Said("server_window.ready_short");
        return button;
    }

    private static Button NavButton(string label, string icon, bool selected, Action pressed) => new()
    {
        Label = label,
        Icon = icon,
        Size = new Vector2(SERVERS_NAV_WIDTH, 32.0f),
        Style = "button_flat",
        Selected = selected,
        Align = Origin.Left,
        OnPressed = pressed
    };

    // A language's mark in a list: ready, something going, something failed, or something left
    private (string Icon, Vector4? Colour) LanguageMark(List<SetupStep> steps)
    {
        var palette = compositor.Skin?.Palette;
        bool failed = false;
        bool checking = false;
        for (int i = 0; i < steps.Count; i++)
        {
            switch (steps[i].State)
            {
                case SetupState.Running:
                case SetupState.Queued:
                    return ("loading~spin", palette?.Accent);
                case SetupState.Failed:
                    failed = true;
                    break;
                case SetupState.Checking:
                    checking = true;
                    break;
            }
        }
        if (failed)
            return ("error", palette?.Error);
        if (checking)
            return ("circle-large-outline", null);
        return HexServerSetup.LeftOf(steps) == 0 ? ("pass-filled", palette?.Success) : ("circle-large-outline", palette?.Warning);
    }

    /* Overview */

    private void FillServersOverview(StackPanel page)
    {
        float width = ServersPageWidth;
        List<HexServerEntry> here = languages.WorkspaceEntries();
        string? folder = languages.SetupFolder;

        page.Add(Words(folder is not null ? Path.GetFileName(folder.TrimEnd('/', '\\')) : Said("server_window.no_folder_eyebrow"), width, SERVERS_SMALL, dim: true));

        if (here.Count == 0)
        {
            page.Add(Words(Said("server_window.nothing_here"), width, SERVERS_DISPLAY, bold: true));
            page.Add(Words(Said("server_window.nothing_here_text"), width, SERVERS_BODY, dim: true));
            page.Add(ActionsRow([ServersButton(Said("server_window.all"), "list-flat", () => ShowServersPage(ServersPage.All), primary: true)]));
            return;
        }

        var perLanguage = new List<(HexServerEntry Entry, List<SetupStep> Steps, int Left)>(here.Count);
        bool checking = false;
        int left = 0;
        int runnable = 0;
        var waiting = new List<string>();
        for (int i = 0; i < here.Count; i++)
        {
            HexServerEntry entry = here[i];
            List<SetupStep> steps = languages.SetupStepsFor(entry);
            int stepLeft = HexServerSetup.LeftOf(steps);
            perLanguage.Add((entry, steps, stepLeft));
            if (!checking && HasStepState(steps, SetupState.Checking))
                checking = true;
            left += stepLeft;
            if (stepLeft > 0)
                waiting.Add(languages.LanguageNameOf(entry));
            runnable += HexServerSetup.RunnableInOrder(steps).Count;
        }

        string heading = checking ? Said("server_window.checking")
            : left == 0 ? Said("server_window.ready")
            : Said(left == 1 ? "server_window.one_left" : "server_window.some_left", ("count", Count(left)), ("languages", Joined(waiting)));
        page.Add(Words(heading, width, SERVERS_DISPLAY, bold: true));
        page.Add(Words(left == 0 && !checking ? Said("server_window.ready_text") : Said("server_window.overview_text"), width, SERVERS_BODY, dim: true));

        // Set up everything, the one primary button, when there's more than one thing it can do
        var actions = new List<UIComponent>();
        if (languages.SettingUpAll)
            actions.Add(ServersButton(Said("server_window.setting_up"), "loading~spin", () => { }, primary: true, enabled: false));
        else if (runnable > 0)
            actions.Add(ServersButton(Said("server_window.set_up_everything"), "play", () => languages.SetupEverything(here), primary: true));
        actions.Add(ServersButton(Said("server_window.check_again"), "refresh", () => languages.ProbeSetup()));
        page.Add(ActionsRow(actions));

        page.Add(new Spacer { Size = new Vector2(width, 6.0f) });
        for (int i = 0; i < perLanguage.Count; i++)
        {
            if (perLanguage[i].Left > 0)
                page.Add(LanguageRow(perLanguage[i].Entry, perLanguage[i].Steps, width));
        }
        for (int i = 0; i < perLanguage.Count; i++)
        {
            if (perLanguage[i].Left == 0)
                page.Add(LanguageRow(perLanguage[i].Entry, perLanguage[i].Steps, width));
        }
    }

    private static bool HasStepState(List<SetupStep> steps, SetupState state)
    {
        for (int i = 0; i < steps.Count; i++)
        {
            if (steps[i].State == state)
                return true;
        }
        return false;
    }

    // A language in a list: its mark, its name and server, where it stands, and the one button that moves it on
    private UIComponent LanguageRow(HexServerEntry entry, List<SetupStep> steps, float width)
    {
        var card = new Panel { Size = new Vector2(width, 0.0f), Radius = 10, Padding = new UIEdges(14, 12, 14, 12), Color = compositor.Skin?.Palette.Raised, Outline = compositor.Skin?.Palette.Border };
        var row = card.Add(new StackPanel { Direction = UIDirection.Horizontal, Spacing = 12, Anchor = Origin.TopLeft, Pivot = Origin.TopLeft });

        var (icon, colour) = LanguageMark(steps);
        row.Add(Words($"{Coloured(colour)}$({icon}){(colour is null ? string.Empty : "[/color]")}", 22, 0.17f));

        SetupStep? next = null;
        for (int i = 0; i < steps.Count; i++)
        {
            if (steps[i].Left)
            {
                next = steps[i];
                break;
            }
        }
        var buttons = new List<UIComponent>();
        if (next is not null && StepButton(entry, next) is { } primary)
            buttons.Add(primary);
        buttons.Add(ServersButton(Said("server_window.open"), "chevron-right", () => ShowServersPage(ServersPage.Language, entry.Name)));
        float buttonsWidth = (buttons.Count - 1) * 6;
        for (int i = 0; i < buttons.Count; i++)
            buttonsWidth += buttons[i].Size.X;

        float textWidth = width - 28 - 22 - 24 - buttonsWidth;
        var words = row.Add(new StackPanel { Spacing = 3, Size = new Vector2(textWidth, 0), Anchor = Origin.TopLeft, Pivot = Origin.TopLeft });
        words.Add(Words($"**{UIRichText.MarkdownLiteral(languages.LanguageNameOf(entry))}**  [color:dim]{UIRichText.MarkdownLiteral(entry.Command)}[/color]", textWidth, 0.145f));
        string state = HasStepState(steps, SetupState.Checking) ? Said("server_window.checking_short")
            : next is null ? Said("server_window.ready_short")
            : StepSentence(next);
        words.Add(Words(state, textWidth, SERVERS_SMALL, dim: true));

        var actions = row.Add(new StackPanel { Direction = UIDirection.Horizontal, Spacing = 6, Anchor = Origin.TopLeft, Pivot = Origin.TopLeft });
        foreach (UIComponent button in buttons)
            actions.Add(button);
        return card;
    }

    // A step as a sentence, for a row that only says the next one
    private string StepSentence(SetupStep step) => step.State switch
    {
        SetupState.Blocked => Said("server_setup.sentence_blocked", ("title", step.Title), ("waits", step.BlockedBy ?? string.Empty)),
        SetupState.Running => Said("server_setup.sentence_running", ("title", step.Title)),
        SetupState.Queued => Said("server_setup.sentence_queued", ("title", step.Title)),
        SetupState.Failed => Said("server_setup.sentence_failed", ("title", step.Title)),
        SetupState.Outdated => Said("server_setup.sentence_outdated", ("title", step.Title)),
        SetupState.Manual => Said("server_setup.sentence_manual", ("title", step.Title)),
        _ => step.Kind == SetupStepKind.Project ? step.Detail : Said("server_setup.sentence_needed", ("title", step.Title))
    };

    // The button that does a step: Install, Update, Run, Try again, Download, or Cancel while it goes. Null for none
    private Button? StepButton(HexServerEntry entry, SetupStep step) => step.State switch
    {
        SetupState.Running or SetupState.Queued => ServersButton(Said("server_setup.cancel"), "debug-stop", () => languages.CancelSetup(step.Key)),
        SetupState.Failed when step.Command is not null => ServersButton(Said("server_setup.try_again"), "refresh", () => languages.RunSetupStep(entry, step), primary: true),
        SetupState.Outdated when step.Command is not null => ServersButton(Said("server_setup.update"), "arrow-circle-up", () => languages.RunSetupStep(entry, step), primary: true),
        SetupState.Needed or SetupState.Optional when step.Command is not null => ServersButton(
            step.Kind == SetupStepKind.Project ? Said("server_setup.run") : Said("server_setup.install"), step.Kind == SetupStepKind.Project ? "play" : "cloud-download",
            () => languages.RunSetupStep(entry, step), primary: step.State == SetupState.Needed),
        SetupState.Manual when step.Download is not null => ServersButton(Said("server_setup.download"), "link-external", () => OpenInBrowser(step.Download), primary: true),
        _ => null
    };

    /* Pieces */

    private static Label Words(string text, float width, float scale, bool dim = false, bool bold = false) => new()
    {
        Text = bold ? $"**{text}**" : text,
        Markdown = true,
        Dim = dim,
        TextScale = scale,
        Wrap = true,
        Size = new Vector2(width, 0),
        Align = Origin.TopLeft,
        Anchor = Origin.TopLeft,
        Pivot = Origin.TopLeft
    };

    private static StackPanel ActionsRow(IEnumerable<UIComponent> actions)
    {
        var row = new StackPanel { Direction = UIDirection.Horizontal, Spacing = 8, Anchor = Origin.TopLeft, Pivot = Origin.TopLeft };
        foreach (UIComponent action in actions)
            row.Add(action);
        return row;
    }

    private static Button ServersButton(string label, string icon, Action pressed, bool primary = false, bool enabled = true, float width = 0, bool flat = false) => new()
    {
        Label = label,
        Icon = icon,
        Size = new Vector2(width > 0 ? width : MathF.Max(96, 44 + label.Length * 7.5f), SERVERS_BUTTON_HEIGHT),
        Primary = primary,
        Enabled = enabled,
        Style = primary ? "button" : flat ? "button_flat" : "button_flat",
        OnPressed = pressed
    };

    private string Coloured(Vector4? colour) => colour is { } c ? $"[color:{HexColour(c)}]" : string.Empty;

    // "C# and Python", "C#, Python and Go"
    private string Joined(List<string> names) => names.Count switch
    {
        0 => string.Empty,
        1 => names[0],
        _ => string.Join(", ", names.Take(names.Count - 1)) + " " + Said("server_window.and") + " " + names[^1]
    };
}
