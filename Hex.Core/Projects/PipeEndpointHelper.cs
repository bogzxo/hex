namespace Hex.Core.Projects;

/// <summary>Shared NamedPipe / Unix domain socket endpoint normalization for IPC hosts.</summary>
internal static class PipeEndpointHelper
{
    public static bool IsUnixSocketEndpoint(string endpoint, out string socketPath)
    {
        if (endpoint.StartsWith("unix:", StringComparison.OrdinalIgnoreCase))
        {
            socketPath = endpoint["unix:".Length..];
            return true;
        }

        if (!OperatingSystem.IsWindows()
            && (endpoint.StartsWith('/') || endpoint.StartsWith("./", StringComparison.Ordinal) || endpoint.EndsWith(".sock", StringComparison.OrdinalIgnoreCase)))
        {
            socketPath = endpoint;
            return true;
        }

        socketPath = string.Empty;
        return false;
    }

    public static string NormalizePipeName(string endpoint)
    {
        const string winPrefix = @"\\.\pipe\";
        return endpoint.StartsWith(winPrefix, StringComparison.OrdinalIgnoreCase)
            ? endpoint[winPrefix.Length..]
            : endpoint;
    }
}
