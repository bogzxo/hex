using System.Buffers;
using System.Buffers.Binary;
using System.Collections.Concurrent;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using Microsoft.Win32.SafeHandles;

namespace Hex.Core;

internal static partial class HexLinkFiles
{
    /// <summary>
    /// A file written if it's still what the writer read, by its hash (<paramref name="baseHash"/>): conflict, with the
    /// hash it has now, when it isn't. A null base is a new file, which conflicts with one that's there. The bytes are
    /// written as they came, so whatever encoding and mark they were in stays. Hands back the new hash.
    /// </summary>
    public static Task<string?> CompareAndReplace(string full, string wire, string? baseHash, byte[]? bytes,
        CancellationToken cancel, bool? executable = null) =>
        CompareAndReplace(full, wire, baseHash, bytes, cancel, executable, directories: null);

    internal sealed class PackDirectories
    {
        private readonly ConcurrentDictionary<string, Lazy<DirectoryInfo>> created = new(PlatformPaths.Comparer);

        public void Ensure(string directory) =>
            _ = created.GetOrAdd(directory, static path => new Lazy<DirectoryInfo>(() => MakeDirectory(path))).Value;
    }

    private static DirectoryInfo MakeDirectory(string directory)
    {
        using var timing = HexLinkSyncTiming.Measure("cas.create-directory");
        return Directory.CreateDirectory(directory);
    }

    internal static async Task<string?> CompareAndReplace(string full, string wire, string? baseHash, byte[]? bytes,
        CancellationToken cancel, bool? executable, PackDirectories? directories)
    {
        using var duration = HexLinkSyncTiming.Measure("cas.small-total");
        if (bytes is { Length: > MOST_READ })
            throw new HexLinkException(HexLinkErrors.TOO_BIG, $"A link writes files of up to {MOST_READ / 1024 / 1024} MB.");
        full = Path.GetFullPath(full);
        cancel.ThrowIfCancellationRequested();
        if (Directory.Exists(full))
            throw HexLinkException.Invalid($"{wire} is a folder.");

        string? temp = null;
        try
        {
            if (bytes is not null)
            {
                string folder = Path.GetDirectoryName(full) ?? throw HexLinkException.Invalid($"{wire} has no parent directory.");
                if (directories is null)
                    MakeDirectory(folder);
                else
                    directories.Ensure(folder);
                temp = Path.Combine(folder, $".{Path.GetFileName(full)}.{Guid.NewGuid():N}.hexlink");
                bool asyncIo = directories is null || bytes.Length > 64 * 1024;
                FileStream staged;
                using (HexLinkSyncTiming.Measure("cas.open-stage"))
                    staged = new FileStream(temp, FileMode.CreateNew, FileAccess.Write, FileShare.None, 4096, useAsync: asyncIo);
                try
                {
                    using var write = HexLinkSyncTiming.Measure("cas.write-stage", bytes.Length);
                    if (asyncIo)
                        await staged.WriteAsync(bytes, cancel).ConfigureAwait(false);
                    else
                        staged.Write(bytes);
                }
                finally
                {
                    using var close = HexLinkSyncTiming.Measure("cas.close-stage");
                    if (asyncIo)
                        await staged.DisposeAsync().ConfigureAwait(false);
                    else
                        staged.Dispose();
                }
            }

            string? next;
            using (HexLinkSyncTiming.Measure("cas.hash-new"))
                next = bytes is null ? null : Hash(bytes);
            IDisposable publication;
            using (HexLinkSyncTiming.Measure("cas.path-lock-wait"))
                publication = await FilePublication.EnterAsync(full, cancel).ConfigureAwait(false);
            using (publication)
            {
                await ReplaceChecked(full, wire, baseHash, temp, executable, cancel).ConfigureAwait(false);
                temp = null;
                return next;
            }
        }
        finally
        {
            if (temp is not null)
            {
                using var cleanup = HexLinkSyncTiming.Measure("cas.clean-stage");
                try { File.Delete(temp); } catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
            }
        }
    }

    /// <summary>
    /// Stages a length- and hash-checked stream beside the destination and publishes it through the same
    /// compare-and-replace gate as a small linked write. The caller owns the source stream.
    /// </summary>
    internal static async Task<string?> CompareAndReplace(string full, string wire, string? baseHash, Stream? source,
        long length, string? expectedHash, CancellationToken cancel, bool? executable = null)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(length);
        full = Path.GetFullPath(full);
        cancel.ThrowIfCancellationRequested();
        if (Directory.Exists(full))
            throw HexLinkException.Invalid($"{wire} is a folder.");

        if (source is null)
        {
            if (baseHash is null)
                throw HexLinkException.Invalid("A streamed deletion needs a base hash.");
            await PublishStreamed(full, wire, baseHash, null, executable, cancel).ConfigureAwait(false);
            return null;
        }

        string folder = Path.GetDirectoryName(full) ?? throw HexLinkException.Invalid($"{wire} has no parent directory.");
        Directory.CreateDirectory(folder);
        string temp = Path.Combine(folder, $".{Path.GetFileName(full)}.{Guid.NewGuid():N}.hexlink");
        byte[] buffer = ArrayPool<byte>.Shared.Rent(256 * 1024);
        try
        {
            string next;
            using (var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256))
            {
                await using var staged = new FileStream(temp, FileMode.CreateNew, FileAccess.Write, FileShare.None, 1, useAsync: true);
                long remaining = length;
                while (remaining != 0)
                {
                    int count = await source.ReadAsync(buffer.AsMemory(0, (int)Math.Min(remaining, buffer.Length)), cancel).ConfigureAwait(false);
                    if (count == 0)
                        throw HexLinkException.Invalid($"The streamed file {wire} ended early.");
                    hash.AppendData(buffer, 0, count);
                    await staged.WriteAsync(buffer.AsMemory(0, count), cancel).ConfigureAwait(false);
                    remaining -= count;
                }
                if (await source.ReadAsync(buffer.AsMemory(0, 1), cancel).ConfigureAwait(false) != 0)
                    throw HexLinkException.Invalid($"The streamed file {wire} exceeded its declared length.");
                next = Convert.ToHexStringLower(hash.GetHashAndReset());
                if (!string.Equals(next, expectedHash, StringComparison.OrdinalIgnoreCase))
                    throw HexLinkException.Invalid($"The streamed file {wire} did not match its SHA-256.");
            }

            await PublishStreamed(full, wire, baseHash, temp, executable, cancel).ConfigureAwait(false);
            return next;
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(buffer);
            try { File.Delete(temp); } catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        }
    }

    private static async Task PublishStreamed(string full, string wire, string? baseHash, string? temp,
        bool? executable, CancellationToken cancel)
    {
        using IDisposable publication = await FilePublication.EnterAsync(full, cancel).ConfigureAwait(false);
        await ReplaceChecked(full, wire, baseHash, temp, executable, cancel, fullHash: true).ConfigureAwait(false);
    }

    internal static IDisposable LockForLocalWrite(string full) => FilePublication.Enter(full);

    private static async Task ReplaceChecked(string full, string wire, string? baseHash, string? temp,
        bool? executable, CancellationToken cancel, bool fullHash = false)
    {
        cancel.ThrowIfCancellationRequested();
        string? now = null;
        try
        {
            if (OperatingSystem.IsWindows() && baseHash is null && temp is not null)
            {
                // A same-directory move with overwrite disabled atomically checks absence and publishes.
                using var publication = HexLinkSyncTiming.Measure("cas.rename-or-delete");
                File.Move(temp, full, overwrite: false);
                return;
            }

            DateTime written;
            using (HexLinkSyncTiming.Measure("cas.destination-stat"))
                written = File.GetLastWriteTimeUtc(full);
            FileStream? opened;
            using (HexLinkSyncTiming.Measure("cas.destination-open"))
                opened = OpenForComparison(full);
            using FileStream? current = opened;
            long length = current?.Length ?? 0;
            if (current is not null && (fullHash || length <= MOST_READ))
            {
                using var rehash = HexLinkSyncTiming.Measure("cas.destination-rehash");
                now = fullHash
                    ? Convert.ToHexStringLower(await SHA256.HashDataAsync(current, cancel).ConfigureAwait(false))
                    : await HashForComparison(current, cancel).ConfigureAwait(false);
            }

            if (baseHash is null ? current is not null : !string.Equals(baseHash, now, StringComparison.OrdinalIgnoreCase))
                throw Conflict(wire, now);

            if (temp is not null && !OperatingSystem.IsWindows() && (current is not null || executable.HasValue))
            {
                const UnixFileMode execute = UnixFileMode.UserExecute | UnixFileMode.GroupExecute | UnixFileMode.OtherExecute;
                UnixFileMode mode = File.GetUnixFileMode(current is null ? temp : full);
                mode = executable switch
                {
                    true => mode | UnixFileMode.UserExecute,
                    false => mode & ~execute,
                    _ => mode
                };
                File.SetUnixFileMode(temp, mode);
            }

            cancel.ThrowIfCancellationRequested();
            if (current is not null && (current.Length != length || File.GetLastWriteTimeUtc(full) != written))
                throw Conflict(wire, null);

            // The open handle denies writers on Windows, while sharing delete for the rename itself. Unix sharing
            // is advisory. The metadata recheck also catches ordinary saves there, up to the final rename window.
            using var publish = HexLinkSyncTiming.Measure("cas.rename-or-delete");
            if (temp is not null)
            {
                if (OperatingSystem.IsWindows() && current is not null)
                    ReplaceWhileOpenOnWindows(temp, full);
                else
                    File.Move(temp, full, overwrite: current is not null);
            }
            else if (current is not null)
                File.Delete(full);
        }
        catch (IOException failure) when ((failure.HResult & 0xffff) is 17 or 32 or 33 or 80 or 183)
        {
            throw Conflict(wire, now ?? HashOf(full));
        }
    }

    private static FileStream? OpenForComparison(string full)
    {
        try
        {
            return new FileStream(full, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete, 4096, useAsync: true);
        }
        catch (IOException e) when (e is FileNotFoundException or DirectoryNotFoundException)
        {
            return null;
        }
    }

    private static async Task<string?> HashForComparison(FileStream current, CancellationToken cancel)
    {
        using IncrementalHash hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        byte[] buffer = ArrayPool<byte>.Shared.Rent(64 * 1024);
        try
        {
            int total = 0;
            while (total <= MOST_READ)
            {
                int read = await current.ReadAsync(buffer.AsMemory(0, Math.Min(buffer.Length, MOST_READ + 1 - total)), cancel).ConfigureAwait(false);
                if (read == 0)
                    return Convert.ToHexStringLower(hash.GetHashAndReset());
                hash.AppendData(buffer, 0, read);
                total += read;
            }
            return null;
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(buffer);
        }
    }

    // MoveFileEx refuses to replace a file with any open handles. FileRenameInfoEx can replace the checked file
    // while we hold its write-denying handle.
    internal static void ReplaceWhileOpenOnWindows(string temp, string full)
    {
        const uint delete = 0x00010000, openExisting = 3;
        const int fileRenameInfoEx = 22, replaceWithOpenHandles = 0x01 | 0x02;
        using SafeFileHandle staged = CreateFile(LongWindowsPath(temp), delete, (uint)(FileShare.ReadWrite | FileShare.Delete),
            0, openExisting, 0, 0);
        if (staged.IsInvalid)
            throw RenameFailure(Marshal.GetLastPInvokeError());

        int lengthOffset = IntPtr.Size * 2;
        int nameOffset = lengthOffset + sizeof(int);
        string path = LongWindowsPath(full);
        int nameBytes = Encoding.Unicode.GetByteCount(path);
        byte[] info = new byte[nameOffset + nameBytes + sizeof(char)];
        BinaryPrimitives.WriteInt32LittleEndian(info, replaceWithOpenHandles);
        BinaryPrimitives.WriteInt32LittleEndian(info.AsSpan(lengthOffset), nameBytes);
        Encoding.Unicode.GetBytes(path, info.AsSpan(nameOffset));
        if (SetFileInformationByHandle(staged, fileRenameInfoEx, info, (uint)info.Length) == 0)
            throw RenameFailure(Marshal.GetLastPInvokeError());
    }

    private static string LongWindowsPath(string path) => path.StartsWith(@"\\?\", StringComparison.Ordinal) ? path
        : path.StartsWith(@"\\", StringComparison.Ordinal) ? @"\\?\UNC\" + path[2..] : @"\\?\" + path;

    private static IOException RenameFailure(int error) =>
        new(new Win32Exception(error).Message, unchecked((int)(0x80070000u | (uint)error)));

    [LibraryImport("kernel32.dll", EntryPoint = "CreateFileW", SetLastError = true, StringMarshalling = StringMarshalling.Utf16)]
    private static partial SafeFileHandle CreateFile(string file, uint access, uint sharing, nint security, uint disposition, uint flags, nint template);

    [LibraryImport("kernel32.dll", SetLastError = true)]
    private static partial int SetFileInformationByHandle(SafeFileHandle handle, int kind, byte[] information, uint size);

    private static HexLinkException Conflict(string wire, string? hash) =>
        new(HexLinkErrors.CONFLICT, $"{wire} changed since it was read.", new JsonObject { ["hash"] = hash });

    /// <summary>
    /// A file written whole or not at all: into a temp file beside it, then moved over it, so a reader or a crash
    /// halfway sees the old file or the new one, never half of one.
    /// </summary>
    public static void WriteAtomic(string full, byte[] bytes) => WriteAtomic(full, (ReadOnlySpan<byte>)bytes);

    public static void WriteAtomic(string full, ReadOnlySpan<byte> bytes)
    {
        string directory = Path.GetDirectoryName(full) is { Length: > 0 } dir ? dir : ".";
        string temp = Path.Combine(directory, $".{Path.GetFileName(full)}.{Guid.NewGuid():N}.hexlink");
        try
        {
            File.WriteAllBytes(temp, bytes);
            File.Move(temp, full, overwrite: true);
        }
        finally
        {
            try { File.Delete(temp); } catch (Exception) { }
        }
    }
}
