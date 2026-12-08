using System.Buffers;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;

namespace Hex.Core;

/// <summary>
/// The workspace's files as a link reaches them, and the jail they're kept in. A path on the wire is
/// <c>folder-name/relative/path</c> with forward slashes, the folder one of the workspace's by its name; nothing else
/// names a file. <see cref="Resolve"/> turns one into a full path here or refuses it: rooted paths, drive letters,
/// <c>..</c>, alternate data streams, Windows' device names and short names, anything under <c>.git</c>, and a path
/// whose links (symbolic links, junctions) lead out of the folder. Everything here is pure enough to be tested alone.
/// </summary>
internal static partial class HexLinkFiles
{
    /// <summary>The biggest file read or written over a link, in bytes.</summary>
    public const int MOST_READ = 8 * 1024 * 1024;

    /// <summary>The most entries a folder's listing gives, the rest left off (and said so).</summary>
    public const int MOST_LISTED = 5000;

    /// <summary>The longest wire path taken.</summary>
    public const int MOST_PATH = 2048;

    private static readonly UTF8Encoding StrictUtf8 = new(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: true);
    private static readonly UnicodeEncoding StrictUtf16Le = new(bigEndian: false, byteOrderMark: false, throwOnInvalidBytes: true);
    private static readonly UnicodeEncoding StrictUtf16Be = new(bigEndian: true, byteOrderMark: false, throwOnInvalidBytes: true);

    /// <summary>The hash a file's bytes are known by, lower-case hex SHA-256.</summary>
    public static string Hash(ReadOnlySpan<byte> bytes) => Convert.ToHexStringLower(SHA256.HashData(bytes));

    /// <summary>The hash of a shareable file as it is now, null when it is absent, unreadable or too large.</summary>
    public static string? HashOf(string full)
    {
        try
        {
            using var stream = new FileStream(full, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            return stream.Length <= MOST_READ ? Hash(ReadBounded(stream, full)) : null;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException || e is HexLinkException { Code: HexLinkErrors.TOO_BIG })
        {
            return null;
        }
    }

    /// <summary>
    /// A workspace file's bytes, read without holding anybody else off it: File.ReadAllBytes shares the file for reading
    /// only, so on Windows the person saving it, or a program appending to it, would fail while a linked device reads.
    /// </summary>
    public static byte[] ReadShared(string full)
    {
        using var stream = new FileStream(full, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        return ReadAll(stream);
    }

    /// <summary>Asynchronously reads a workspace file with the same sharing as <see cref="ReadShared"/>.</summary>
    public static async Task<byte[]> ReadSharedAsync(string full, CancellationToken cancel)
    {
        using var stream = new FileStream(full, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete,
            bufferSize: 4096, useAsync: true);
        using var bytes = new MemoryStream(stream.Length is > 0 and < int.MaxValue ? (int)stream.Length : 0);
        await stream.CopyToAsync(bytes, cancel).ConfigureAwait(false);
        return bytes.ToArray();
    }

    // All of a stream, the length it has now a guess only, a file being written may grow or shrink as it's read
    private static byte[] ReadAll(FileStream stream)
    {
        var bytes = new MemoryStream(stream.Length is > 0 and < int.MaxValue ? (int)stream.Length : 0);
        stream.CopyTo(bytes);
        return bytes.ToArray();
    }

    /// <summary>
    /// A file read for sending: its text with the encoding it was in and its line ends when it's text (UTF-8, or UTF-8
    /// or UTF-16 with a byte order mark), its bytes as base64 otherwise, the hash of its bytes, its size and when it was
    /// last changed (Unix milliseconds). Too big past <see cref="MOST_READ"/>.
    /// </summary>
    public static JsonObject Read(string full, string wire)
    {
        var info = new FileInfo(full);
        if (!info.Exists)
            throw HexLinkException.NotFound($"There's no file {wire}.");
        if (info.Length > MOST_READ)
            throw new HexLinkException(HexLinkErrors.TOO_BIG, $"{wire} is {info.Length / 1024 / 1024} MB, a link reads files of up to {MOST_READ / 1024 / 1024} MB.", new JsonObject { ["size"] = info.Length });

        byte[] bytes;
        try
        {
            using var stream = new FileStream(full, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            bytes = ReadBounded(stream, wire);
        }
        catch (FileNotFoundException)
        {
            throw HexLinkException.NotFound($"There's no file {wire}.");
        }
        var read = new JsonObject
        {
            ["path"] = wire,
            ["hash"] = Hash(bytes),
            ["size"] = bytes.Length,
            ["modified"] = new DateTimeOffset(info.LastWriteTimeUtc).ToUnixTimeMilliseconds()
        };

        if (Decode(bytes) is { } text)
        {
            read["text"] = text.Text;
            read["encoding"] = text.Encoding;
            read["eol"] = Eol(text.Text);
        }
        else
        {
            read["base64"] = Convert.ToBase64String(bytes);
            read["encoding"] = "binary";
            read["eol"] = string.Empty;
        }

        return read;
    }

    internal static byte[] ReadBounded(Stream stream, string wire)
    {
        using var bytes = new MemoryStream(stream.CanSeek ? (int)Math.Min(stream.Length, MOST_READ) : 0);
        byte[] buffer = ArrayPool<byte>.Shared.Rent(64 * 1024);
        try
        {
            while (bytes.Length < MOST_READ)
            {
                int read = stream.Read(buffer, 0, (int)Math.Min(buffer.Length, MOST_READ - bytes.Length));
                if (read == 0)
                    return bytes.ToArray();
                bytes.Write(buffer, 0, read);
            }
            if (stream.ReadByte() >= 0)
                throw new HexLinkException(HexLinkErrors.TOO_BIG, $"{wire} exceeds the {MOST_READ / 1024 / 1024} MB read limit.",
                    new JsonObject { ["size"] = MOST_READ + 1 });
            return bytes.ToArray();
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(buffer);
        }
    }

    /// <summary>
    /// Bytes as text when they are, and the encoding they're in: utf-8-bom, utf-16le and utf-16be (with their marks),
    /// or plain utf-8. Null for anything else, or text with a NUL in it, which is a binary file that happens to decode.
    /// </summary>
    public static (string Text, string Encoding)? Decode(byte[] bytes)
    {
        (Encoding encoding, int skip, string name) = bytes switch
        {
            [0xEF, 0xBB, 0xBF, ..] => ((Encoding)StrictUtf8, 3, "utf-8-bom"),
            [0xFF, 0xFE, ..] => (StrictUtf16Le, 2, "utf-16le"),
            [0xFE, 0xFF, ..] => (StrictUtf16Be, 2, "utf-16be"),
            _ => (StrictUtf8, 0, "utf-8")
        };

        try
        {
            string text = encoding.GetString(bytes, skip, bytes.Length - skip);
            return text.Contains('\0') ? null : (text, name);
        }
        catch (DecoderFallbackException)
        {
            return null;
        }
        catch (ArgumentException)
        {
            return null;
        }
    }

    /// <summary>Text made bytes again in an encoding <see cref="Decode"/> named, its mark in front, null for a name it doesn't know.</summary>
    public static byte[]? Encode(string text, string encoding) => encoding switch
    {
        "utf-8" => Encoding.UTF8.GetBytes(text),
        "utf-8-bom" => [0xEF, 0xBB, 0xBF, .. Encoding.UTF8.GetBytes(text)],
        "utf-16le" => [0xFF, 0xFE, .. Encoding.Unicode.GetBytes(text)],
        "utf-16be" => [0xFE, 0xFF, .. Encoding.BigEndianUnicode.GetBytes(text)],
        _ => null
    };

    /// <summary>The line ends text has, crlf, lf or cr by the first one, empty for one line.</summary>
    public static string Eol(string text)
    {
        int at = text.IndexOfAny('\r', '\n');
        if (at < 0)
            return string.Empty;
        return text[at] == '\n' ? "lf" : at + 1 < text.Length && text[at + 1] == '\n' ? "crlf" : "cr";
    }

    /// <summary>
    /// Writes a file whole and at once (beside it, then moved over it), readable and writable by its user alone where the
    /// OS has modes, the mode set before a byte is written so there's no moment it's anyone's to read.
    /// </summary>
    public static void WriteUserOnly(string path, byte[] bytes, bool overwrite = true)
    {
        string next = $"{path}.{Guid.NewGuid():N}.new";
        try
        {
            if (OperatingSystem.IsWindows())
            {
                using var stream = new FileStream(next, FileMode.CreateNew, FileAccess.Write, FileShare.None);
                stream.Write(bytes);
            }
            else
            {
                var options = new FileStreamOptions
                {
                    Mode = FileMode.CreateNew,
                    Access = FileAccess.Write,
                    UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite
                };
                using (var stream = new FileStream(next, options))
                    stream.Write(bytes);
                File.SetUnixFileMode(next, UnixFileMode.UserRead | UnixFileMode.UserWrite);
            }
            if (overwrite && OperatingSystem.IsWindows() && File.Exists(path))
                ReplaceWhileOpenOnWindows(next, path);
            else
                File.Move(next, path, overwrite);
        }
        finally
        {
            try { File.Delete(next); } catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        }
    }
}
