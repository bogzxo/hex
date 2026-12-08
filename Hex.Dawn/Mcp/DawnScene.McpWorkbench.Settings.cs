using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

using Hex.Core.Modules;

using Horizon.Core;
using Horizon.HIDL.Runtime;

namespace Hex.Dawn;

internal sealed partial class DawnScene
{
    /// <summary>The settings an agent can read and change, the editor's, its text's and the terminal's. Not Windows's own.</summary>
    private List<ISettingsSource> McpSettingsSources() =>
        // Every editor setting, Local AI's too: the window shows those as one row to the Local AI window, agents still read and set them
        [new EditorSource(this, all: true), .. settingSources.Select(added => added.Source()), new TerminalSettingsSource(terminals, Hex.Shell.EditorSettingsCatalog.THEME)];

    private static string McpValue(IRuntimeValue? value) => value switch
    {
        null => "(nothing)",
        BooleanValue flag => flag.Value ? "true" : "false",
        NumberValue number => number.Value.ToString(System.Globalization.CultureInfo.InvariantCulture),
        StringValue text => JsonValue.Create(text.Value).ToJsonString(),
        ObjectValue made => HexJson.FromHidl(made)?.ToJsonString() ?? "{}",
        _ => value.ToString() ?? string.Empty
    };

    private static bool McpAppearanceKey(string key) => key is "theme" or "theme_mode" or "material" or "motion"
        or "decorative_effects" or "effect_typing_sparks" or "hdr" or "hdr_simulate" or "reduce_on_battery" or "preset" or "presets" or "ui_animation";

    private HexAppearanceState ResolveMcpAppearance() => HexAppearanceState.Resolve(settings, ReadAppearanceEnvironment());

    private static string? AppearanceRenameNote(string key) =>
        AppearanceMigration.RenamedTo(key) is { } to ? $"The setting '{key}' was renamed. Use {to}." : null;

    private static string[]? AppearanceChoices(string key) => key switch
    {
        "theme_mode" => ["system", "light", "dark"],
        "material" => ["solid", "glass", "acrylic"],
        "motion" => ["system", "reduced"],
        "hdr" => ["auto", "off"],
        _ => null
    };

    private bool SetMcpAppearance(string key, IRuntimeValue value)
    {
        switch (key, value)
        {
            case ("editor_skin", StringValue named) when Horizon.UI.Skinning.UISkins.Find(named.Value) is not null:
                UseEditorSkin(named.Value, null, save: true);
                return true;
            case ("editor_skin", StringValue named):
                // The old MCP row also took the title of a skin and theme from its choices.
                var selectedSkin = EditorSkins().Find(choice => choice.Text == named.Value);
                if (selectedSkin.Skin is null)
                    return false;
                UseEditorSkin(selectedSkin.Skin.Name, selectedSkin.Theme, save: true);
                return true;
            case ("editor_theme", StringValue named):
                if (Horizon.UI.Skinning.UISkins.Find(settings.EditorSkin)?.Has(named.Value) != true)
                    return false;
                UseEditorSkin(settings.EditorSkin, named.Value, save: true);
                return true;
            case ("look", StringValue picked):
                settings.Preset = picked.Value;
                break;
            case ("looks", ObjectValue saved):
                var converted = new Dictionary<string, IRuntimeValue>(StringComparer.Ordinal) { ["looks"] = saved };
                AppearanceMigration.MapWorkspace(converted, settings);
                settings.TryApply("presets", converted["presets"]);
                break;
            case ("effect_glass", BooleanValue glass):
                return SetMcpAppearance("material", new StringValue(glass.Value ? "glass" : "solid"));
            case (AppearanceMigration.McpFollowSystem, BooleanValue follow):
                return SetMcpAppearance("theme_mode", new StringValue(follow.Value ? "system" : HexSettings.ModeOf(settings.EditorSkin, settings.EditorTheme)));
            case (AppearanceMigration.McpBatterySdr, BooleanValue battery):
                return SetMcpAppearance("reduce_on_battery", battery);
            case ("hdr_mode", StringValue { Value: "auto" or "on" or "off" } hdr):
                settings.HdrSimulate = hdr.Value == "on";
                return SetMcpAppearance("hdr", new StringValue(hdr.Value == "off" ? "off" : "auto"));
            case (AppearanceMigration.McpCaretMotion, BooleanValue motion):
                return SetMcpAppearance("caret_glide", new NumberValue(motion.Value ? (settings.CaretGlide > 0 ? settings.CaretGlide : EditorSettingsCatalog.CARET_GLIDE) : 0));
            case ("effects", StringValue { Value: "none" or "subtle" or "all" } effects):
                settings.DecorativeEffects = effects.Value != "none";
                settings.EffectTypingSparks = effects.Value == "all";
                ApplyEffects();
                break;
            default:
                IRuntimeValue? current = settings.ValueOf(key);
                if (!HexSettings.IsKnown(key) || AppearanceRenameNote(key) is not null || current is null || current.GetType() != value.GetType()
                    || AppearanceChoices(key) is { } choices && value is StringValue selected && !choices.Contains(selected.Value)
                    || key == "theme" && value is StringValue namedTheme && !IsAppearanceTheme(namedTheme.Value))
                    return false;

                if (settings.IsOverridden(key))
                    settings.SetUser(key, value);
                else
                    settings.TryApply(key, value);

                if (key is "theme" or "theme_mode")
                    AppearanceSettingChanged();
                else
                    ApplyEffects();
                if (key is "hdr" or "hdr_simulate" or "reduce_on_battery")
                {
                    hdrHeadroomSettled = false;
                    Engine.WindowManager?.RequestSmooth();
                }
                break;
        }

        SaveSettings();
        RefreshAppearanceSettings();
        lookPicker?.Refresh();
        return true;
    }

    private static bool IsAppearanceTheme(string theme) =>
        HexAppearance.Families.Any(family => family.Key == theme) || ThemeCards.MoreThemes().Any(choice => choice.Key == theme);

    private IEnumerable<McpToolResult?> SettingsGet(JsonObject arguments)
    {
        var said = new StringBuilder();
        string? key = arguments.String("key"), find = arguments.String("find"), section = arguments.String("section");
        if (section is null or SettingsSections.EDITOR)
        {
            if (key == "appearance_now")
            {
                yield return McpToolResult.Text(ResolveMcpAppearance().Describe());
                yield break;
            }
            if (key is not null && (McpAppearanceKey(key) || AppearanceRenameNote(key) is not null))
            {
                string? note = AppearanceRenameNote(key);
                yield return McpToolResult.Text($"{key} = {McpValue(note is null ? settings.ValueOf(key) : AppearanceMigration.McpValue(settings, key))}" + (note is null ? "" : $"\n{note}"));
                yield break;
            }
            if (key is null)
            {
                if (find is null || "appearance_now".Contains(find, StringComparison.OrdinalIgnoreCase))
                    said.AppendLine($"appearance_now = {ResolveMcpAppearance().Describe()}");
                foreach (string name in settings.EditorValues().Keys.Where(McpAppearanceKey))
                    if (find is null || name.Contains(find, StringComparison.OrdinalIgnoreCase))
                        said.AppendLine($"{name} = {McpValue(settings.ValueOf(name))}");
            }
        }

        foreach (ISettingsSource source in McpSettingsSources())
        {
            if (section is not null && source.Section != section)
                continue;
            foreach (UISetting setting in source.Settings)
            {
                if (setting.ButtonsOnly || source.Section == SettingsSections.EDITOR && McpAppearanceKey(setting.Key))
                    continue;
                if (key is not null)
                {
                    if (setting.Key != key)
                        continue;
                    string choices = setting.Choices is { Length: > 0 } listed ? $"\nOne of {string.Join(", ", listed)}." : string.Empty;
                    yield return McpToolResult.Text($"{setting.Key} = {McpValue(EditorSettingsCatalog.Masked(setting.Key, source.Get(setting.Key)))} ({setting.Kind}, {source.Section} section, comes as {McpValue(source.Default(setting.Key))}"
                        + $"{(source.IsModified(setting.Key) ? ", changed" : string.Empty)}).\n{setting.Title}. {Plain(setting.Help)}{choices}");
                    yield break;
                }
                if (find is not null && !setting.Key.Contains(find, StringComparison.OrdinalIgnoreCase) && !setting.Title.Contains(find, StringComparison.OrdinalIgnoreCase))
                    continue;
                said.Append($"{setting.Key} = {McpValue(EditorSettingsCatalog.Masked(setting.Key, source.Get(setting.Key)))}  ({setting.Title}{(source.IsModified(setting.Key) ? ", changed" : string.Empty)})\n");
            }
        }

        yield return key is not null
            ? McpToolResult.Error($"There's no setting {key}. hex_settings_get with find looks for one.")
            : McpToolResult.Text(said.Length > 0 ? said.ToString() : "No setting matches.");
    }

    private IEnumerable<McpToolResult?> SettingsSet(JsonObject arguments)
    {
        string key = arguments.String("key") ?? string.Empty;
        string? section = arguments.String("section");
        string? rename = section is null or SettingsSections.EDITOR ? AppearanceRenameNote(key) : null;
        if (section is null or SettingsSections.EDITOR)
        {
            if (key == "appearance_now")
            {
                yield return McpToolResult.Error("appearance_now is read-only.");
                yield break;
            }
            if (McpAppearanceKey(key) || rename is not null)
            {
                IRuntimeValue value = HexJson.ToHidl(arguments["value"]);
                if (!SetMcpAppearance(key, value))
                {
                    yield return McpToolResult.Error(AppearanceChoices(key) is { } choices
                        ? $"{key} is one of {string.Join(", ", choices)}." : $"That value is not valid for {key}.");
                    yield break;
                }
                yield return McpToolResult.Text($"{key} = {McpValue(settings.ValueOf(key))} now." + (rename is null ? "" : $"\n{rename}"));
                yield break;
            }
        }

        // Settings that open Hex to other machines, decide where code is sent, move agent data, or hold secrets stay hand-edited
        string? blocked = key switch
        {
            "mcp_server" => "mcp_server is the door you came in by, it's only changed by hand.",
            "link" or "link_port" or "link_discoverable" => $"{key} opens Hex to other machines, it's only changed by hand.",
            "edit_predictions" or "edit_predictions_terminal" or "edit_predictions_share" or "edit_predictions_api_url" or "edit_predictions_provider" => $"{key} decides where code is sent, it's only changed by hand in the settings window.",
            _ when HexSettings.AgentsCannotSet(key) => $"{key} is only changed by hand in the settings window (agent data is kept where it says, and Discord presence shares what you do outside Hex).",
            _ when EditorSettingsCatalog.IsSecret(key) => $"{key} is a secret, it's only changed by hand in the settings window.",
            _ => null
        };
        if (blocked is not null)
        {
            yield return McpToolResult.Error(blocked);
            yield break;
        }

        foreach (ISettingsSource source in McpSettingsSources())
        {
            if (section is not null && source.Section != section
                || source.Settings.FirstOrDefault(setting => setting.Key == key && !setting.ButtonsOnly) is not { } setting)
                continue;

            JsonNode? given = arguments["value"];
            IRuntimeValue? value = (setting.Kind, given?.GetValueKind()) switch
            {
                (UIFormKind.Flag, JsonValueKind.True or JsonValueKind.False) => Values.Bool(given!.GetValue<bool>()),
                (UIFormKind.Number or UIFormKind.Whole, JsonValueKind.Number) => new NumberValue((float)given!.GetValue<double>()),
                (UIFormKind.Text or UIFormKind.Choice or UIFormKind.Cards, JsonValueKind.String) => new StringValue(given!.GetValue<string>()),
                _ => null
            };
            if (value is null)
            {
                yield return McpToolResult.Error($"{key} is a {setting.Kind} setting, give it {(setting.Kind switch { UIFormKind.Flag => "true or false", UIFormKind.Number or UIFormKind.Whole => "a number", UIFormKind.Text or UIFormKind.Choice or UIFormKind.Cards => "a string", _ => "a value hex_settings_set can't make, change it in the settings window" })}.");
                yield break;
            }
            if (setting.Kind is UIFormKind.Choice or UIFormKind.Cards && setting.Choices is { Length: > 0 } choices && !choices.Contains(((StringValue)value).Value))
            {
                yield return McpToolResult.Error($"{key} is one of {string.Join(", ", choices)}.");
                yield break;
            }
            if (source.Section == SettingsSections.EDITOR && value is BooleanValue flag && HexModuleCatalog.FindSettingKey(key) is { } module)
            {
                var plan = HexModuleCatalog.Graph.Plan(module.Id, flag.Value, settings.ModuleEnabled);
                if (plan is null)
                {
                    yield return McpToolResult.Error(Said("modules.cannot_enable"));
                    yield break;
                }
                string? cascade = ModuleSettingsUi.CascadeNote(module.Id, flag.Value, plan);
                if (!flag.Value && cascade is not null && arguments["cascade"]?.GetValue<bool>() != true)
                {
                    string names = ModuleSettingsUi.Names(plan.Where(change => change.Module.Id != module.Id).Select(change => change.Module.Id));
                    yield return McpToolResult.Error(Said("modules.disable_dependents_title", ("names", names)) + " Set cascade to true to confirm.");
                    yield break;
                }
                if (plan.Count > 0)
                    ApplyModuleSettings(settings, plan);
                yield return null;
                yield return McpToolResult.Text($"{key} = {McpValue(source.Get(key))} now." + (cascade is null ? "" : $"\n{cascade}"));
                yield break;
            }

            source.Set(key, value);
            settingsView?.Refresh();
            yield return null;
            yield return McpToolResult.Text($"{key} = {McpValue(source.Get(key))} now." + (rename is null ? "" : $"\n{rename}"));
            yield break;
        }

        yield return McpToolResult.Error($"There's no setting {key}. hex_settings_get with find looks for one.");
    }

    private IEnumerable<McpToolResult?> WaitFor(JsonObject arguments)
    {
        string condition = arguments.String("condition") ?? "idle";
        string value = arguments.String("value") ?? string.Empty;
        if (condition is "file_open" or "text" or "text_gone" or "status" or "task_done" && value.Length == 0)
        {
            yield return McpToolResult.Error($"Waiting for {condition} needs a value.");
            yield break;
        }

        string? path = condition == "file_open" ? McpPath(value) : null;
        string? valueName = value.Length > 0 ? Path.GetFileName(value) : null;
        int quietTicks = 0;
        bool ProblemsMet()
        {
            GatherProblems();
            if (value.Length == 0)
                return problemList.Count > 0;
            for (int i = 0; i < problemList.Count; i++)
                if (Path.GetFileName(problemList[i].Path).Equals(valueName, StringComparison.OrdinalIgnoreCase)
                    || problemList[i].Path.Contains(value, StringComparison.OrdinalIgnoreCase))
                    return true;
            return false;
        }
        bool Met() => condition switch
        {
            "idle" => (quietTicks = Working || UIKeyboard.Room < 256 ? 0 : quietTicks + 1) >= 3,
            "file_open" => document.Path is { } now && PlatformPaths.Same(Path.GetFullPath(now), path!),
            "dialog" => chrome.Dialog is { IsOpen: true } || SettingsWindow is not null,
            "no_dialog" => chrome.Dialog is not { IsOpen: true },
            "text" => McpFindText(value, out _) is not null,
            "text_gone" => McpFindText(value, out _) is null,
            "status" => Plain(messageItem.Text).Contains(value, StringComparison.OrdinalIgnoreCase),
            "task_done" => tasks.Tasks().Find(task => task.Name.Equals(value, StringComparison.OrdinalIgnoreCase)) is { } ran && tasks.Exits.ContainsKey(HexTasks.TabOf(ran)),
            "problems" => ProblemsMet(),
            _ => true
        };

        var waited = Stopwatch.StartNew();
        double timeout = Math.Clamp(arguments.Number("timeout") ?? 10.0, 0.1, 600.0);
        while (!Met())
        {
            if (waited.Elapsed.TotalSeconds > timeout)
            {
                yield return McpToolResult.Error($"{condition}{(value.Length > 0 ? $" \"{value}\"" : string.Empty)} wasn't true after {timeout:0.#} seconds.");
                yield break;
            }
            yield return null;
        }

        yield return McpToolResult.Text($"{condition}{(value.Length > 0 ? $" \"{value}\"" : string.Empty)} after {waited.Elapsed.TotalSeconds:0.00} seconds.");
    }

    /// <summary>
    /// The self test of a few suites in a Hex of its own, the way --selftest runs it, and what it printed boiled down to
    /// the tally and what failed. Its window comes up and goes again by itself. Off the editor's thread start to end.
    /// </summary>
    private static async Task<McpToolResult> SelfTestRun(JsonObject arguments, CancellationToken cancel)
    {
        string[] suites = (arguments.String("suites") ?? string.Empty).Split([' ', ','], StringSplitOptions.RemoveEmptyEntries);
        if (suites.Length == 0)
            return McpToolResult.Error("Say which suites, \"list\" lists them.");

        bool list = suites is ["list"];
        var start = new ProcessStartInfo(System.Environment.ProcessPath ?? Path.Combine(Hex.Core.HexHost.ProgramFolder, "Hex.exe"))
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            RedirectStandardInput = true
        };
        start.ArgumentList.Add("--selftest");
        foreach (string suite in list ? ["nothing-of-that-name"] : suites)
            start.ArgumentList.Add(suite);
        start.ArgumentList.Add("--exit");
        // The size the suites are written for. Without it the window took the screen's, and the checks of what fits a
        // narrow or crowded editor failed for an agent where they passed for anybody running them by hand
        start.ArgumentList.Add("--size");
        start.ArgumentList.Add("1600x900");
        start.Environment["HORIZON_AUDIO"] = "off";

        var lines = new List<string>();
        using var process = new Process { StartInfo = start };
        process.OutputDataReceived += (_, line) => { if (line.Data is { } said) lock (lines) lines.Add(said); };
        process.ErrorDataReceived += (_, line) => { if (line.Data is { } said) lock (lines) lines.Add(said); };
        process.Start();
        process.BeginOutputReadLine();
        process.BeginErrorReadLine();

        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        timeout.CancelAfter(TimeSpan.FromSeconds(Math.Clamp(arguments.Number("timeout") ?? 600.0, 10.0, 3600.0)));
        bool ended = true;
        try { await process.WaitForExitAsync(timeout.Token); }
        catch (OperationCanceledException)
        {
            ended = false;
            try { process.Kill(entireProcessTree: true); } catch (Exception) { }
        }

        const string prefix = "[Hex self-test]";
        var said = new List<string>();
        var details = new List<string>();
        var seen = new HashSet<string>(StringComparer.Ordinal);
        lock (lines)
        {
            foreach (string line in lines)
            {
                if (!line.StartsWith(prefix, StringComparison.Ordinal))
                    continue;
                string raw = line[prefix.Length..], trimmed = raw.Trim();
                said.Add(trimmed);
                // What a check printed to say why, indented under it, which is what an agent needs to put a failure right
                if (details.Count < 40 && raw.StartsWith("   ", StringComparison.Ordinal) && seen.Add(trimmed))
                    details.Add(trimmed);
            }
        }

        if (list)
        {
            int after = said.FindIndex(line => line.StartsWith("there is no", StringComparison.Ordinal));
            return McpToolResult.Text($"The suites are\n{(after >= 0 ? string.Join('\n', said.GetRange(after + 1, said.Count - after - 1)) : string.Empty)}");
        }

        var failed = new List<string>();
        var timings = new StringBuilder();
        string? tally = null;
        foreach (string line in said)
        {
            if (line.StartsWith("FAIL", StringComparison.Ordinal) || line.StartsWith("step threw", StringComparison.Ordinal))
                failed.Add(line);
            if (line.Contains("checks passed", StringComparison.Ordinal))
                tally = line;
            if (line.EndsWith(" s", StringComparison.Ordinal) && line.Contains(" took ", StringComparison.Ordinal))
                timings.Append(line).Append('\n');
        }
        var report = new StringBuilder($"{string.Join(' ', suites)}: {tally ?? "no tally, it didn't get to the end"}{(ended ? $", exit code {process.ExitCode}" : ", stopped at the timeout")}.\n").Append(timings);
        if (failed.Count > 0)
        {
            report.Append($"{failed.Count} failed\n").AppendJoin('\n', failed);
            if (details.Count > 0)
                report.Append("\n\nWhat the checks printed\n").AppendJoin('\n', details);
        }

        return ended && process.ExitCode == 0 ? McpToolResult.Text(report.ToString()) : McpToolResult.Error(report.ToString());
    }
}
