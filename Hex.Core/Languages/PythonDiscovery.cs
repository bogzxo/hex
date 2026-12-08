using System.Security;

namespace Hex.Core;

/// <summary>Discovers Python executables installed on this machine without starting any external tool.</summary>
internal static class PythonDiscovery
{
    /// <summary>
    /// The Pythons on this machine, the ones on the PATH first, then Conda, uv, pyenv, and where python.org's installer
    /// and Homebrew put them. Windows' own python.exe that only opens the Store isn't one.
    /// </summary>
    public static List<string> FindPythons() => FindPythons(workspaceFolders: null);

    /// <summary>
    /// Discovers Python executables, checking workspace virtual/Conda environments in <paramref name="workspaceFolders"/>
    /// first, followed by active environment variables, PATH, Conda, uv, pyenv, and standard system installs.
    /// </summary>
    public static List<string> FindPythons(IEnumerable<string>? workspaceFolders)
    {
        var found = new List<string>();
        void Add(string? path)
        {
            if (string.IsNullOrWhiteSpace(path))
                return;

            try
            {
                string full = Path.GetFullPath(path.Trim().Trim('"'));
                if (!File.Exists(full) || full.Contains("WindowsApps", StringComparison.OrdinalIgnoreCase))
                    return;
                if (!found.Any(seen => PlatformPaths.Same(seen, full)))
                    found.Add(full);
            }
            catch (Exception e) when (e is ArgumentException or NotSupportedException or PathTooLongException)
            {
            }
        }

        void AddEnv(string? envFolder)
        {
            if (string.IsNullOrWhiteSpace(envFolder))
                return;

            try
            {
                string full = Path.GetFullPath(envFolder.Trim().Trim('"'));
                if (OperatingSystem.IsWindows())
                {
                    string scripts = Path.Combine(full, "Scripts", "python.exe");
                    if (File.Exists(scripts))
                    {
                        Add(scripts);
                        return;
                    }
                    Add(Path.Combine(full, "python.exe"));
                }
                else
                {
                    string py = Path.Combine(full, "bin", "python");
                    if (File.Exists(py))
                    {
                        Add(py);
                        return;
                    }
                    Add(Path.Combine(full, "bin", "python3"));
                }
            }
            catch (Exception e) when (e is ArgumentException or NotSupportedException or PathTooLongException)
            {
            }
        }

        IEnumerable<string> Subdirectories(string folder, bool descending = false)
        {
            if (!Directory.Exists(folder))
                return [];

            try
            {
                IEnumerable<string> dirs = Directory.EnumerateDirectories(folder);
                return descending ? dirs.OrderDescending(StringComparer.OrdinalIgnoreCase) : dirs.Order(StringComparer.OrdinalIgnoreCase);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or SecurityException)
            {
                return [];
            }
        }

        if (workspaceFolders is not null)
        {
            foreach (string rawFolder in workspaceFolders)
            {
                if (string.IsNullOrWhiteSpace(rawFolder))
                    continue;
                string fullFolder;
                try { fullFolder = Path.GetFullPath(rawFolder.Trim().Trim('"')); }
                catch (Exception e) when (e is ArgumentException or NotSupportedException or PathTooLongException) { continue; }

                if (!Directory.Exists(fullFolder))
                    continue;

                Add(PythonEnvironment.Selected(fullFolder));
                foreach (string envName in (string[])[".venv", "venv", ".conda", "env"])
                    AddEnv(Path.Combine(fullFolder, envName));
            }
        }

        AddEnv(Environment.GetEnvironmentVariable("VIRTUAL_ENV"));
        AddEnv(Environment.GetEnvironmentVariable("CONDA_PREFIX"));
        AddEnv(Environment.GetEnvironmentVariable("UV_PROJECT_ENVIRONMENT"));

        string[] names = OperatingSystem.IsWindows() ? ["python.exe"] : ["python3", "python"];
        foreach (string folder in (Environment.GetEnvironmentVariable("PATH") ?? string.Empty).Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries))
        {
            foreach (string name in names)
                Add(Path.Combine(folder.Trim('"'), name));
        }

        string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        AddCondaEnvironments(home, AddEnv, Subdirectories);
        AddUvPythons(home, AddEnv, Subdirectories);
        AddPyenvPythons(home, AddEnv, Subdirectories);

        if (OperatingSystem.IsWindows())
        {
            string programs = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "Python");
            foreach (string version in Subdirectories(programs, descending: true))
            {
                if (Path.GetFileName(version).StartsWith("Python3", StringComparison.OrdinalIgnoreCase))
                    Add(Path.Combine(version, "python.exe"));
            }
        }
        else
        {
            foreach (string path in (string[])["/opt/homebrew/bin/python3", "/usr/local/bin/python3", "/usr/bin/python3"])
                Add(path);
        }

        return found;
    }

    private static void AddCondaEnvironments(string home, Action<string?> addEnv, Func<string, bool, IEnumerable<string>> subdirectories)
    {
        if (Environment.GetEnvironmentVariable("CONDA_ENVS_DIRS") is { Length: > 0 } condaEnvsDirs)
        {
            foreach (string dir in condaEnvsDirs.Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries))
            {
                foreach (string env in subdirectories(dir.Trim('"'), false))
                    addEnv(env);
            }
        }

        if (!string.IsNullOrEmpty(home))
        {
            string environmentsTxt = Path.Combine(home, ".conda", "environments.txt");
            if (File.Exists(environmentsTxt))
            {
                try
                {
                    foreach (string line in File.ReadLines(environmentsTxt))
                    {
                        if (!string.IsNullOrWhiteSpace(line))
                            addEnv(line);
                    }
                }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException or SecurityException)
                {
                }
            }

            foreach (string env in subdirectories(Path.Combine(home, ".conda", "envs"), false))
                addEnv(env);
        }

        var condaRoots = new List<string>();
        string[] folderNames = ["miniconda3", "anaconda3", "miniforge3", "mambaforge", "micromamba"];
        if (!string.IsNullOrEmpty(home))
        {
            foreach (string name in folderNames)
                condaRoots.Add(Path.Combine(home, name));
        }

        if (OperatingSystem.IsWindows())
        {
            string localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            string programData = Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData);
            foreach (string name in folderNames)
            {
                if (!string.IsNullOrEmpty(localAppData))
                    condaRoots.Add(Path.Combine(localAppData, name));
                if (!string.IsNullOrEmpty(programData))
                    condaRoots.Add(Path.Combine(programData, name));
            }
        }
        else
        {
            condaRoots.Add("/opt/conda");
            condaRoots.Add("/opt/miniconda3");
            condaRoots.Add("/opt/anaconda3");
        }

        foreach (string root in condaRoots)
        {
            if (!Directory.Exists(root))
                continue;
            addEnv(root);
            foreach (string env in subdirectories(Path.Combine(root, "envs"), false))
                addEnv(env);
        }
    }

    private static void AddUvPythons(string home, Action<string?> addEnv, Func<string, bool, IEnumerable<string>> subdirectories)
    {
        var roots = new List<string>();
        if (Environment.GetEnvironmentVariable("UV_PYTHON_INSTALL_DIR") is { Length: > 0 } configured)
            roots.Add(configured.Trim().Trim('"'));

        if (OperatingSystem.IsWindows())
        {
            string appData = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
            string localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            if (!string.IsNullOrEmpty(appData))
                roots.Add(Path.Combine(appData, "uv", "python"));
            if (!string.IsNullOrEmpty(localAppData))
                roots.Add(Path.Combine(localAppData, "uv", "python"));
        }
        else if (!string.IsNullOrEmpty(home))
        {
            roots.Add(Path.Combine(home, ".local", "share", "uv", "python"));
            if (OperatingSystem.IsMacOS())
                roots.Add(Path.Combine(home, "Library", "Application Support", "uv", "python"));
        }

        foreach (string root in roots)
        {
            foreach (string install in subdirectories(root, true))
                addEnv(install);
        }
    }

    private static void AddPyenvPythons(string home, Action<string?> addEnv, Func<string, bool, IEnumerable<string>> subdirectories)
    {
        var roots = new List<string>();
        if (Environment.GetEnvironmentVariable("PYENV_ROOT") is { Length: > 0 } configured)
            roots.Add(configured.Trim().Trim('"'));

        if (!string.IsNullOrEmpty(home))
        {
            if (OperatingSystem.IsWindows())
                roots.Add(Path.Combine(home, ".pyenv", "pyenv-win"));
            roots.Add(Path.Combine(home, ".pyenv"));
        }

        foreach (string root in roots)
        {
            foreach (string version in subdirectories(Path.Combine(root, "versions"), true))
            {
                addEnv(version);
                foreach (string nestedEnv in subdirectories(Path.Combine(version, "envs"), false))
                    addEnv(nestedEnv);
            }
        }
    }
}
