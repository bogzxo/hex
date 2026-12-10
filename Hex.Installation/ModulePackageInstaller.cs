using System.IO.Compression;
using System.Security.Cryptography;

using Hex.Core.Modules;

namespace Hex.Installation;

/// <summary>Outcome of installing, verifying, or uninstalling an independent Hex module package.</summary>
public sealed record ModuleInstallResult(
    bool Success,
    string? ModuleId,
    string? Version,
    string? InstalledDirectory,
    string? Error = null);

/// <summary>
/// Installs, verifies (SHA-256), stages side-by-side versions (<c>modules/&lt;id&gt;/&lt;version&gt;/</c> +
/// <c>active.txt</c>), and uninstalls individual Hex module packages without touching <c>Hex.exe</c> or
/// breaking signed app bundles.
/// </summary>
public static class ModulePackageInstaller
{
    /// <summary>
    /// Installs a module package from a <c>.zip</c> archive into <paramref name="dataDir"/>
    /// (<c>&lt;dataDir&gt;/modules/&lt;id&gt;/&lt;version&gt;/</c>) and atomically updates <c>active.txt</c>.
    /// </summary>
    public static ModuleInstallResult InstallFromZip(
        string zipPath,
        string dataDir,
        string? expectedArchiveSha256 = null,
        string expectedHostAbi = HexModuleManifest.CURRENT_HOST_ABI)
    {
        if (string.IsNullOrWhiteSpace(zipPath) || !File.Exists(zipPath))
            return new ModuleInstallResult(false, null, null, null, $"Module package archive not found: '{zipPath}'.");

        if (!string.IsNullOrWhiteSpace(expectedArchiveSha256) && !VerifyFileSha256(zipPath, expectedArchiveSha256))
            return new ModuleInstallResult(false, null, null, null, $"SHA-256 verification failed for '{zipPath}'.");

        string stagingRoot = Path.Combine(Path.GetTempPath(), $"hex-mod-stage-{Guid.NewGuid():N}");
        try
        {
            Directory.CreateDirectory(stagingRoot);
            ExtractZipSafely(zipPath, stagingRoot);
            return InstallFromDirectory(stagingRoot, dataDir, expectedHostAbi);
        }
        catch (Exception ex) when (ex is not OutOfMemoryException)
        {
            return new ModuleInstallResult(false, null, null, null, ex.Message);
        }
        finally
        {
            TryDeleteDirectory(stagingRoot);
        }
    }

    /// <summary>
    /// Installs a module from an unpacked directory containing <c>module.json</c> into side-by-side versioned storage
    /// under <c>&lt;dataDir&gt;/modules/&lt;id&gt;/&lt;version&gt;/</c> and atomically switches <c>active.txt</c>.
    /// </summary>
    public static ModuleInstallResult InstallFromDirectory(
        string sourceDirectory,
        string dataDir,
        string expectedHostAbi = HexModuleManifest.CURRENT_HOST_ABI)
    {
        if (string.IsNullOrWhiteSpace(sourceDirectory) || !Directory.Exists(sourceDirectory))
            return new ModuleInstallResult(false, null, null, null, $"Module source directory not found: '{sourceDirectory}'.");

        string manifestPath = Path.Combine(sourceDirectory, HexModuleManifest.FILE_NAME);
        if (!HexModuleManifest.TryReadFile(manifestPath, out HexModuleManifest? manifest, out string? error) || manifest is null)
            return new ModuleInstallResult(false, null, null, null, error ?? "Invalid module.json.");

        if (!IsSafeSegment(manifest.Id))
            return new ModuleInstallResult(false, manifest.Id, manifest.Version, null, $"Unsafe module id '{manifest.Id}'.");

        if (!IsSafeSegment(manifest.Version))
            return new ModuleInstallResult(false, manifest.Id, manifest.Version, null, $"Unsafe module version '{manifest.Version}'.");

        if (!manifest.IsHostAbiCompatible(expectedHostAbi))
            return new ModuleInstallResult(false, manifest.Id, manifest.Version, null,
                $"Module '{manifest.Id}' requires hostAbi '{manifest.HostAbi}', expected '{expectedHostAbi}'.");

        // Verify entry artifact SHA-256 if declared in module.json
        if (!string.IsNullOrWhiteSpace(manifest.Sha256))
        {
            string? targetFile = ResolvePrimaryArtifact(sourceDirectory, manifest);
            if (targetFile is null || !File.Exists(targetFile))
                return new ModuleInstallResult(false, manifest.Id, manifest.Version, null,
                    $"Module '{manifest.Id}' declares sha256 but its primary artifact is missing.");
            if (!VerifyFileSha256(targetFile, manifest.Sha256))
                return new ModuleInstallResult(false, manifest.Id, manifest.Version, null,
                    $"SHA-256 mismatch for '{Path.GetFileName(targetFile)}' in module '{manifest.Id}' v{manifest.Version}.");
        }

        // Verify all declared files exist inside sourceDirectory without path escape
        foreach (string relFile in manifest.Files)
        {
            string checkedPath = InstallPaths.Under(sourceDirectory, relFile.Replace('\\', '/'));
            if (!File.Exists(checkedPath))
                return new ModuleInstallResult(false, manifest.Id, manifest.Version, null,
                    $"Declared module file missing: '{relFile}'.");
        }

        string modulesRoot = Path.Combine(dataDir, HexModuleDiscovery.MODULES_FOLDER);
        string moduleRoot = Path.Combine(modulesRoot, manifest.Id);
        string versionDir = Path.Combine(moduleRoot, manifest.Version);
        string tempStage = Path.Combine(moduleRoot, $".stage-{manifest.Version}-{Guid.NewGuid():N}");

        try
        {
            Directory.CreateDirectory(moduleRoot);
            InstallPaths.NoLinks(moduleRoot, dataDir);
            InstallPaths.CopyTree(sourceDirectory, tempStage);

            // If this exact version already exists, replace it only if not locked; otherwise stage side-by-side.
            if (Directory.Exists(versionDir))
            {
                string backupDir = Path.Combine(moduleRoot, $".old-{manifest.Version}-{Guid.NewGuid():N}");
                try
                {
                    Directory.Move(versionDir, backupDir);
                    Directory.Move(tempStage, versionDir);
                    TryDeleteDirectory(backupDir);
                }
                catch (IOException)
                {
                    // Existing version files may be locked by a running Hex instance; stage into a unique suffix.
                    string suffixedVersion = $"{manifest.Version}+{DateTime.UtcNow:yyyyMMddHHmmss}";
                    versionDir = Path.Combine(moduleRoot, suffixedVersion);
                    Directory.Move(tempStage, versionDir);
                    WriteActivePointer(moduleRoot, suffixedVersion);
                    return new ModuleInstallResult(true, manifest.Id, suffixedVersion, versionDir);
                }
            }
            else
            {
                Directory.Move(tempStage, versionDir);
            }

            WriteActivePointer(moduleRoot, manifest.Version);
            return new ModuleInstallResult(true, manifest.Id, manifest.Version, versionDir);
        }
        catch (Exception ex) when (ex is not OutOfMemoryException)
        {
            TryDeleteDirectory(tempStage);
            return new ModuleInstallResult(false, manifest.Id, manifest.Version, null, ex.Message);
        }
    }

    /// <summary>Switches <c>active.txt</c> to an already-installed side-by-side version (supports instant rollback).</summary>
    public static ModuleInstallResult SetActiveVersion(string dataDir, string moduleId, string version)
    {
        if (!IsSafeSegment(moduleId) || !IsSafeSegment(version))
            return new ModuleInstallResult(false, moduleId, version, null, "Invalid module ID or version.");

        string moduleRoot = Path.Combine(dataDir, HexModuleDiscovery.MODULES_FOLDER, moduleId);
        string versionDir = Path.Combine(moduleRoot, version);
        string manifestPath = Path.Combine(versionDir, HexModuleManifest.FILE_NAME);
        if (!File.Exists(manifestPath))
            return new ModuleInstallResult(false, moduleId, version, null, $"Version '{version}' of module '{moduleId}' is not installed.");

        WriteActivePointer(moduleRoot, version);
        return new ModuleInstallResult(true, moduleId, version, versionDir);
    }

    /// <summary>
    /// Uninstalls a user-installed module from <paramref name="dataDir"/> without touching <c>Hex.exe</c>.
    /// Removes <c>active.txt</c> immediately and deletes versioned folders that are not locked by a running process.
    /// </summary>
    public static ModuleInstallResult Uninstall(string dataDir, string moduleId)
    {
        if (!IsSafeSegment(moduleId))
            return new ModuleInstallResult(false, moduleId, null, null, $"Invalid module ID '{moduleId}'.");

        string moduleRoot = Path.Combine(dataDir, HexModuleDiscovery.MODULES_FOLDER, moduleId);
        if (!Directory.Exists(moduleRoot))
            return new ModuleInstallResult(true, moduleId, null, null);

        string activePointer = Path.Combine(moduleRoot, HexModuleManifest.ACTIVE_POINTER_FILE);
        try
        {
            if (File.Exists(activePointer))
                File.Delete(activePointer);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return new ModuleInstallResult(false, moduleId, null, moduleRoot, $"Could not deactivate module '{moduleId}': {ex.Message}");
        }

        TryDeleteDirectory(moduleRoot);
        return new ModuleInstallResult(true, moduleId, null, moduleRoot);
    }

    /// <summary>Deletes inactive side-by-side versions for <paramref name="moduleId"/>, ignoring any locked directories.</summary>
    public static int PruneInactiveVersions(string dataDir, string moduleId)
    {
        if (!IsSafeSegment(moduleId))
            return 0;

        string moduleRoot = Path.Combine(dataDir, HexModuleDiscovery.MODULES_FOLDER, moduleId);
        if (!Directory.Exists(moduleRoot))
            return 0;

        string activePointer = Path.Combine(moduleRoot, HexModuleManifest.ACTIVE_POINTER_FILE);
        string? activeVersion = File.Exists(activePointer) ? File.ReadAllText(activePointer).Trim() : null;

        int pruned = 0;
        foreach (string dir in Directory.EnumerateDirectories(moduleRoot))
        {
            string name = Path.GetFileName(dir);
            if (!string.IsNullOrWhiteSpace(activeVersion) && string.Equals(name, activeVersion, StringComparison.OrdinalIgnoreCase))
                continue;
            if (TryDeleteDirectory(dir))
                pruned++;
        }
        return pruned;
    }

    /// <summary>Computes the lowercase hexadecimal SHA-256 digest of a file on disk.</summary>
    public static string ComputeFileSha256(string filePath)
    {
        using FileStream stream = File.OpenRead(filePath);
        byte[] hash = SHA256.HashData(stream);
        return Convert.ToHexStringLower(hash);
    }

    /// <summary>Verifies that <paramref name="filePath"/> matches <paramref name="expectedHex"/> (SHA-256, case-insensitive).</summary>
    public static bool VerifyFileSha256(string filePath, string expectedHex)
    {
        if (string.IsNullOrWhiteSpace(expectedHex) || !File.Exists(filePath))
            return false;

        string expected = expectedHex.Trim();
        if (expected.StartsWith("sha256:", StringComparison.OrdinalIgnoreCase))
            expected = expected[7..].Trim();

        string actual = ComputeFileSha256(filePath);
        return string.Equals(actual, expected, StringComparison.OrdinalIgnoreCase);
    }

    private static string? ResolvePrimaryArtifact(string directory, HexModuleManifest manifest)
    {
        if (manifest.EntryAssembly is { Length: > 0 } asm)
            return InstallPaths.Under(directory, asm.Replace('\\', '/'));

        if (manifest.NativeLibrary is { Length: > 0 } nativeLib)
        {
            string[] candidates = OperatingSystem.IsWindows()
                ? [$"{nativeLib}.dll"]
                : OperatingSystem.IsMacOS()
                    ? [$"lib{nativeLib}.dylib", $"{nativeLib}.dylib"]
                    : [$"lib{nativeLib}.so", $"{nativeLib}.so"];

            foreach (string candidate in candidates)
            {
                string full = Path.Combine(directory, candidate);
                if (File.Exists(full))
                    return full;
            }
        }

        return null;
    }

    private static void WriteActivePointer(string moduleRoot, string version)
    {
        string target = Path.Combine(moduleRoot, HexModuleManifest.ACTIVE_POINTER_FILE);
        string temp = target + $".tmp.{Guid.NewGuid():N}";
        File.WriteAllText(temp, version + "\n");
        File.Move(temp, target, overwrite: true);
    }

    private static void ExtractZipSafely(string zipPath, string destinationRoot)
    {
        using ZipArchive archive = ZipFile.OpenRead(zipPath);
        foreach (ZipArchiveEntry entry in archive.Entries)
        {
            string normalized = entry.FullName.Replace('\\', '/');
            if (string.IsNullOrEmpty(normalized) || normalized.EndsWith('/'))
                continue;

            string destination = InstallPaths.Under(destinationRoot, normalized);
            if (Path.GetDirectoryName(destination) is { Length: > 0 } dir)
                Directory.CreateDirectory(dir);
            entry.ExtractToFile(destination, overwrite: true);
        }
    }

    private static bool IsSafeSegment(string segment) =>
        !string.IsNullOrWhiteSpace(segment)
        && segment is not ("." or "..")
        && !segment.Contains('/')
        && !segment.Contains('\\')
        && !segment.Contains(':')
        && !segment.EndsWith(' ')
        && !segment.EndsWith('.');

    private static bool TryDeleteDirectory(string path)
    {
        if (!Directory.Exists(path))
            return true;

        try
        {
            Directory.Delete(path, recursive: true);
            return true;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }
}
