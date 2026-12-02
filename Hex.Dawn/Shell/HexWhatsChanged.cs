using Hex.Shell;

using Horizon.Content;
using Horizon.HIDL;
using Horizon.HIDL.Runtime;
using Horizon.UI;
using Horizon.UI.Components;

namespace Hex.Dawn;

/// <summary>A release summary shipped with Dawn. The text fields are localisation keys.</summary>
internal static class HexWhatsChanged
{
    internal const string Asset = "Assets/hex/whats_changed.hor";
    internal const string Setting = "whats_changed_on_update";
    internal const string PanelCommand = "menus.panel";
    internal const string TabOverviewCommand = "menus.tab_overview";

    internal sealed record Release(string Version, string Codename, DateOnly Date, string Headline,
        Entry[] Highlights, Entry[] Also)
    {
        internal IEnumerable<string> CommandIds => Highlights.Concat(Also)
            .SelectMany(entry => new[] { entry.Shortcut, CommandOf(entry.Action), CommandOf(entry.Secondary) })
            .OfType<string>().Distinct(StringComparer.Ordinal);

        private static string? CommandOf(Link? link) => link is { Kind: ActionKind.Command } ? link.Target : null;
    }

    internal enum ActionKind { Command, Settings, Acrylic }

    internal sealed record Link(string Label, ActionKind Kind, string Target);

    internal sealed record Entry(string Icon, string Title, string? Detail, string? Shortcut, Link? Action,
        Link? Secondary, string[] Platforms)
    {
        internal bool IsVisible(string platform, HexAppearanceEnvironment environment) =>
            (Platforms.Length == 0 || Platforms.Contains(platform, StringComparer.Ordinal))
            && (Action?.Kind != ActionKind.Acrylic || CanTryAcrylic(environment));
    }

    internal readonly record struct Startup(bool Show, bool Remember);

    /// <summary>A downgrade leaves the highest seen version in place. A missing or invalid marker starts a fresh history.</summary>
    internal static Startup Decide(string current, string? seen, bool enabled, bool hasRelease)
    {
        if (!Version.TryParse(current, out Version? running))
            return default;
        if (!Version.TryParse(seen?.Trim(), out Version? previous))
            return new(Show: false, Remember: true);

        static Version Complete(Version version) =>
            new(version.Major, version.Minor, Math.Max(0, version.Build), Math.Max(0, version.Revision));

        return Complete(running) > Complete(previous)
            ? new(Show: enabled && hasRelease, Remember: true)
            : default;
    }

    internal static bool CanTryAcrylic(HexAppearanceEnvironment environment) =>
        SettingsPageTexts.CanUseAcrylic(environment) && !environment.Contrast
        && !environment.ReduceTransparency && environment.BackdropAvailable;

    internal static string ShortcutText(MenuItem? command) =>
        command?.Shortcut is { Length: > 0 } keys ? UIShortcutText.Shown(keys) : string.Empty;

    internal static Release[] Read(string path)
    {
        var runtime = new HIDLRuntime { Output = null };
        runtime.Run(ContentFiles.ReadAllText(path));
        if (runtime.UserScope.Lookup("releases") is not ListValue releases)
            throw new FormatException("What's Changed must declare a releases list.");

        return [.. releases.Items.Select(value =>
        {
            var fields = Object(value);
            return new Release(Required(fields, "version"), Required(fields, "codename"),
                DateOnly.ParseExact(Required(fields, "date"), "yyyy-MM-dd", System.Globalization.CultureInfo.InvariantCulture),
                Required(fields, "headline"), Entries(fields, "highlights"), Entries(fields, "also"));
        })];
    }

    private static Entry[] Entries(Dictionary<string, IRuntimeValue> fields, string key) =>
        [.. List(fields, key).Select(value =>
        {
            var entry = Object(value);
            return new Entry(Text(entry, "icon") ?? string.Empty, Required(entry, "title"),
                Text(entry, "detail"), Text(entry, "shortcut"), ReadLink(entry, "action"), ReadLink(entry, "secondary"),
                [.. List(entry, "platforms").Select(platform => platform is StringValue text
                    ? text.Value : throw new FormatException("A What's Changed platform must be a string."))]);
        })];

    private static Link? ReadLink(Dictionary<string, IRuntimeValue> fields, string key)
    {
        if (!fields.TryGetValue(key, out var value))
            return null;
        var link = Object(value);
        return Required(link, "kind") switch
        {
            "command" => new(Required(link, "label"), ActionKind.Command, Required(link, "target")),
            "settings" => new(Required(link, "label"), ActionKind.Settings, Required(link, "target")),
            "acrylic" => new(Required(link, "label"), ActionKind.Acrylic, string.Empty),
            _ => throw new FormatException("Unknown What's Changed action.")
        };
    }

    private static Dictionary<string, IRuntimeValue> Object(IRuntimeValue value) =>
        value is ObjectValue entry ? entry.Properties : throw new FormatException("A What's Changed entry must be an object.");

    private static IEnumerable<IRuntimeValue> List(Dictionary<string, IRuntimeValue> fields, string key) =>
        !fields.TryGetValue(key, out var value) ? [] : value is ListValue list ? list.Items
            : throw new FormatException($"What's Changed: {key} must be a list.");

    private static string? Text(Dictionary<string, IRuntimeValue> fields, string key) =>
        !fields.TryGetValue(key, out var value) ? null : value is StringValue text ? text.Value
            : throw new FormatException($"What's Changed: {key} must be a string.");

    private static string Required(Dictionary<string, IRuntimeValue> fields, string key) =>
        Text(fields, key) is { Length: > 0 } text ? text : throw new FormatException($"What's Changed: {key} is required.");
}
