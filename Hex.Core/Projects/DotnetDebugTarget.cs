using System.Text.Json.Nodes;

namespace Hex.Core.Projects;

/// <summary>One evaluated build context for the binary being debugged.</summary>
internal static class DotnetDebugTarget
{
    public static List<string> BuildArguments(string project, string configuration, string? framework, DotnetRuntimeOptions? runtime = null)
    {
        List<string> arguments = ["build", project, "-c", configuration, "-nologo", "-v", "q"];
        if (!string.IsNullOrEmpty(framework)) arguments.AddRange(["--framework", framework]);
        runtime?.AddArguments(arguments);
        return arguments;
    }

    public static List<string> BuildWithPropertiesArguments(string project, string configuration, string? framework, string properties, DotnetRuntimeOptions? runtime = null)
    {
        List<string> arguments = BuildArguments(project, configuration, framework, runtime);
        arguments.AddRange(["-t:Build", "-getProperty:" + properties]);
        return arguments;
    }

    /// <summary>
    /// Extracts the trailing MSBuild <c>-getProperty</c> JSON object from a combined <c>dotnet build</c> output,
    /// returning the remaining build output so diagnostics and logs do not contain raw JSON.
    /// </summary>
    public static string SplitBuildProperties(string project, string buildOutput, out DotnetEvaluation? evaluation)
    {
        evaluation = null;
        if (string.IsNullOrEmpty(buildOutput))
            return buildOutput;

        for (int index = buildOutput.Length - 1; index >= 0; index--)
        {
            if (buildOutput[index] != '{' || (index > 0 && buildOutput[index - 1] != '\n'))
                continue;

            int end = JsonObjectEnd(buildOutput, index);
            if (end < 0)
                continue;

            string slice = buildOutput[index..(end + 1)];
            try
            {
                if (JsonNode.Parse(slice) is not JsonObject root || root["Properties"] is not JsonObject)
                    continue;
                evaluation = DotnetEvaluation.Parse(project, slice);
                string before = buildOutput[..index].TrimEnd('\r', '\n');
                string after = buildOutput[(end + 1)..].TrimStart('\r', '\n');
                if (before.Length == 0) return after;
                if (after.Length == 0) return before;
                return before + "\n" + after;
            }
            catch (System.Text.Json.JsonException)
            {
            }
        }

        return buildOutput;
    }

    private static int JsonObjectEnd(string text, int start)
    {
        int depth = 0;
        bool inString = false;
        bool escaped = false;
        for (int i = start; i < text.Length; i++)
        {
            char c = text[i];
            if (inString)
            {
                if (escaped) { escaped = false; continue; }
                if (c == '\\') { escaped = true; continue; }
                if (c == '"') inString = false;
                continue;
            }

            if (c == '"') { inString = true; continue; }
            if (c == '{') depth++;
            else if (c == '}' && --depth == 0) return i;
        }

        return -1;
    }

    public static List<string> PropertyArguments(string project, string configuration, string? framework, string properties, DotnetRuntimeOptions? runtime = null)
    {
        // -getProperty without a target evaluates only. --no-restore also prevents the build CLI's implicit restore.
        // The CLI owns --arch/--os inference and its command-line marker properties; hand-built RIDs lose that context.
        List<string> arguments = runtime?.Any == true ? ["build", project, "--no-restore"] : ["msbuild", project];
        arguments.AddRange(["-getProperty:" + properties, "-p:Configuration=" + Escape(configuration), "-nologo"]);
        if (!string.IsNullOrEmpty(framework)) arguments.Add("-p:TargetFramework=" + Escape(framework));
        runtime?.AddArguments(arguments);
        return arguments;
    }

    public static IReadOnlyList<string> Frameworks(DotnetEvaluation evaluation)
    {
        string single = evaluation.Properties.GetValueOrDefault("TargetFramework") ?? string.Empty;
        if (!string.IsNullOrWhiteSpace(single)) return [single.Trim()];
        return (evaluation.Properties.GetValueOrDefault("TargetFrameworks") ?? string.Empty)
            .Split(';', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries).Distinct(StringComparer.OrdinalIgnoreCase).ToArray();
    }

    public static (string Program, IReadOnlyList<string> PrefixArguments) LaunchTarget(DotnetEvaluation evaluation, DotnetRuntimeOptions? runtime = null)
    {
        // The SDK's apphost owns OS/architecture selection. Launching its DLL instead can bypass that selection.
        bool selected = runtime?.Any == true || !string.IsNullOrEmpty(evaluation.Properties.GetValueOrDefault("RuntimeIdentifier"));
        string? command = evaluation.Properties.GetValueOrDefault("RunCommand");
        return selected && !string.IsNullOrWhiteSpace(command)
            ? (command, DotnetCommandLine.Words(evaluation.Properties.GetValueOrDefault("RunArguments") ?? string.Empty))
            : (evaluation.TargetPath, []);
    }

    private static string Escape(string value) => value.Replace("%", "%25", StringComparison.Ordinal).Replace(";", "%3B", StringComparison.Ordinal).Replace(",", "%2C", StringComparison.Ordinal);
}
