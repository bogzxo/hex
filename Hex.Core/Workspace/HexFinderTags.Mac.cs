using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using System.Text;

namespace Hex.Core;

/// <summary>
/// Two-way macOS Finder color tag mapping and native <c>NSURLTagNamesKey</c> bridge.
/// Pure tag-name and color-index conversions run on every platform; native reads and writes
/// execute only on macOS via the Objective-C runtime and are NativeAOT-safe.
/// </summary>
internal static unsafe class HexFinderTagsMac
{
    private const string OBJC = "/usr/lib/libobjc.A.dylib";
    private const string FOUNDATION = "/System/Library/Frameworks/Foundation.framework/Foundation";

    private static nint tagNamesKeyCached;
    private static int tagNamesKeyInitialized;

    /// <summary>
    /// Converts a <see cref="HexFinderTag"/> bitmask to canonical macOS Finder color tag names
    /// in standard Finder order (Red, Orange, Yellow, Green, Blue, Purple, Gray).
    /// </summary>
    public static string[] ToFinderTagNames(HexFinderTag tags)
    {
        if (tags == HexFinderTag.None)
            return [];

        var names = new List<string>(7);
        foreach (HexFinderTag flag in HexFinderTags.All)
        {
            if ((tags & flag) != 0)
                names.Add(HexFinderTags.NameOf(flag));
        }

        return names.Count == 0 ? [] : [.. names];
    }

    /// <summary>
    /// Parses a single macOS Finder tag string into a <see cref="HexFinderTag"/>.
    /// Handles both plain names (<c>"Red"</c>, <c>"Gray"</c>) and raw xattr entries carrying
    /// Finder's trailing <c>\n&lt;0..7&gt;</c> color index suffix (e.g. <c>"Red\n6"</c>, <c>"Review\n4"</c>).
    /// </summary>
    public static HexFinderTag ParseFinderTagName(string? raw)
    {
        if (string.IsNullOrWhiteSpace(raw))
            return HexFinderTag.None;

        ReadOnlySpan<char> span = raw.AsSpan();
        int newline = span.IndexOf('\n');
        ReadOnlySpan<char> namePart = newline >= 0 ? span[..newline] : span;
        namePart = namePart.Trim();

        if (!namePart.IsEmpty && HexFinderTags.TryParseName(namePart.ToString(), out HexFinderTag byName))
            return byName;

        if (newline >= 0 && newline + 1 < span.Length)
        {
            ReadOnlySpan<char> suffix = span[(newline + 1)..].Trim();
            if (int.TryParse(suffix, out int colorIndex))
                return FromFinderColorIndex(colorIndex);
        }

        return HexFinderTag.None;
    }

    /// <summary>
    /// Parses a sequence of raw macOS Finder tag strings into a combined <see cref="HexFinderTag"/> bitmask.
    /// </summary>
    public static HexFinderTag ParseFinderTagList(IEnumerable<string?>? rawTags)
    {
        if (rawTags is null)
            return HexFinderTag.None;

        HexFinderTag mask = HexFinderTag.None;
        foreach (string? raw in rawTags)
            mask |= ParseFinderTagName(raw);
        return mask;
    }

    /// <summary>
    /// Maps a macOS Finder label color index (1=Gray, 2=Green, 3=Purple, 4=Blue, 5=Yellow, 6=Red, 7=Orange)
    /// to its <see cref="HexFinderTag"/> flag.
    /// </summary>
    public static HexFinderTag FromFinderColorIndex(int colorIndex) => colorIndex switch
    {
        1 => HexFinderTag.Gray,
        2 => HexFinderTag.Green,
        3 => HexFinderTag.Purple,
        4 => HexFinderTag.Blue,
        5 => HexFinderTag.Yellow,
        6 => HexFinderTag.Red,
        7 => HexFinderTag.Orange,
        _ => HexFinderTag.None
    };

    /// <summary>
    /// Maps a single <see cref="HexFinderTag"/> flag to macOS Finder's color index (1..7, or 0 for None).
    /// </summary>
    public static int ToFinderColorIndex(HexFinderTag tag) => tag switch
    {
        HexFinderTag.Gray => 1,
        HexFinderTag.Green => 2,
        HexFinderTag.Purple => 3,
        HexFinderTag.Blue => 4,
        HexFinderTag.Yellow => 5,
        HexFinderTag.Red => 6,
        HexFinderTag.Orange => 7,
        _ => 0
    };

    /// <summary>
    /// Merges updated <paramref name="hexTags"/> with any existing Finder tag strings on disk,
    /// preserving custom non-color Finder tags while replacing standard color tags.
    /// </summary>
    public static string[] MergeFinderTagNames(IEnumerable<string>? existingTags, HexFinderTag hexTags)
    {
        var merged = new List<string>(8);
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        if (existingTags is not null)
        {
            foreach (string raw in existingTags)
            {
                if (string.IsNullOrWhiteSpace(raw))
                    continue;

                // Preserve user-defined custom tags that do not map to one of the 7 standard color tags.
                if (ParseFinderTagName(raw) == HexFinderTag.None)
                {
                    string clean = StripColorSuffix(raw);
                    if (clean.Length > 0 && seen.Add(clean))
                        merged.Add(clean);
                }
            }
        }

        foreach (HexFinderTag flag in HexFinderTags.All)
        {
            if ((hexTags & flag) != 0)
            {
                string name = HexFinderTags.NameOf(flag);
                if (seen.Add(name))
                    merged.Add(name);
            }
        }

        return merged.Count == 0 ? [] : [.. merged];
    }

    /// <summary>Strips a trailing Finder <c>\n&lt;index&gt;</c> suffix from a raw tag string.</summary>
    public static string StripColorSuffix(string? raw)
    {
        if (string.IsNullOrWhiteSpace(raw))
            return string.Empty;

        int newline = raw.IndexOf('\n');
        return (newline >= 0 ? raw[..newline] : raw).Trim();
    }

    /// <summary>
    /// Reads macOS Finder color tags for <paramref name="path"/> via <c>NSURLTagNamesKey</c>.
    /// Safe no-op returning <c>false</c> on non-macOS platforms or when the file does not exist.
    /// </summary>
    public static bool TryReadTags(string path, out HexFinderTag tags)
    {
        tags = HexFinderTag.None;
        if (!OperatingSystem.IsMacOS() || string.IsNullOrWhiteSpace(path))
            return false;

        if (!File.Exists(path) && !Directory.Exists(path))
            return false;

        string[]? raw = ReadNativeTagNames(path);
        if (raw is null)
            return false;

        tags = ParseFinderTagList(raw);
        return true;
    }

    /// <summary>
    /// Writes macOS Finder color tags for <paramref name="path"/> via <c>[NSURL setResourceValue:forKey:error:]</c>
    /// (<c>NSURLTagNamesKey</c>), preserving any custom uncolored Finder tags already attached to the item.
    /// Safe no-op returning <c>false</c> on non-macOS platforms.
    /// </summary>
    public static bool TryWriteTags(string path, HexFinderTag tags)
    {
        if (!OperatingSystem.IsMacOS() || string.IsNullOrWhiteSpace(path))
            return false;

        if (!File.Exists(path) && !Directory.Exists(path))
            return false;

        string[]? existing = ReadNativeTagNames(path);
        string[] merged = MergeFinderTagNames(existing, tags);
        return WriteNativeTagNames(path, merged);
    }

    [SupportedOSPlatform("macos")]
    private static string[]? ReadNativeTagNames(string path)
    {
        try
        {
            nint pool = objc_autoreleasePoolPush();
            try
            {
                nint key = GetTagNamesKey();
                if (key == 0)
                    return null;

                nint nsPath = CreateNSString(path);
                if (nsPath == 0)
                    return null;

                nint url = Send(objc_getClass("NSURL"), sel_registerName("fileURLWithPath:"), nsPath);
                if (url == 0)
                    return null;

                nint keys = Send(objc_getClass("NSArray"), sel_registerName("arrayWithObject:"), key);
                if (keys == 0)
                    return null;

                nint error = 0;
                nint values = Send(url, sel_registerName("resourceValuesForKeys:error:"), keys, (nint)(&error));
                if (values == 0)
                    return null;

                nint tagArray = Send(values, sel_registerName("objectForKey:"), key);
                if (tagArray == 0)
                    return [];

                // NSNull indicates the key has no value set on the file.
                nint nsNullClass = objc_getClass("NSNull");
                if (nsNullClass != 0 && SendBool(tagArray, sel_registerName("isKindOfClass:"), nsNullClass) != 0)
                    return [];

                nuint count = SendUInt(tagArray, sel_registerName("count"));
                if (count == 0)
                    return [];

                var result = new string[count];
                nint objectAtIndexSel = sel_registerName("objectAtIndex:");
                nint utf8Sel = sel_registerName("UTF8String");
                for (nuint i = 0; i < count; i++)
                {
                    nint item = SendIndex(tagArray, objectAtIndexSel, i);
                    nint utf8 = item == 0 ? 0 : Send(item, utf8Sel);
                    result[i] = utf8 == 0 ? string.Empty : (Marshal.PtrToStringUTF8(utf8) ?? string.Empty);
                }

                return result;
            }
            finally
            {
                objc_autoreleasePoolPop(pool);
            }
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            return null;
        }
    }

    [SupportedOSPlatform("macos")]
    private static bool WriteNativeTagNames(string path, string[] tagNames)
    {
        try
        {
            nint pool = objc_autoreleasePoolPush();
            try
            {
                nint key = GetTagNamesKey();
                if (key == 0)
                    return false;

                nint nsPath = CreateNSString(path);
                if (nsPath == 0)
                    return false;

                nint url = Send(objc_getClass("NSURL"), sel_registerName("fileURLWithPath:"), nsPath);
                if (url == 0)
                    return false;

                nint arrayClass = objc_getClass("NSMutableArray");
                nint nsArray = SendIndex(arrayClass, sel_registerName("arrayWithCapacity:"), (nuint)tagNames.Length);
                if (nsArray == 0)
                    return false;

                nint addSel = sel_registerName("addObject:");
                for (int i = 0; i < tagNames.Length; i++)
                {
                    nint item = CreateNSString(tagNames[i]);
                    if (item != 0)
                        SendVoid(nsArray, addSel, item);
                }

                nint error = 0;
                byte ok = SendBool(url, sel_registerName("setResourceValue:forKey:error:"), nsArray, key, (nint)(&error));
                return ok != 0;
            }
            finally
            {
                objc_autoreleasePoolPop(pool);
            }
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            return false;
        }
    }

    [SupportedOSPlatform("macos")]
    private static nint GetTagNamesKey()
    {
        if (Volatile.Read(ref tagNamesKeyInitialized) != 0)
            return tagNamesKeyCached;

        nint key = 0;
        if (NativeLibrary.TryLoad(FOUNDATION, out nint foundation)
            && NativeLibrary.TryGetExport(foundation, "NSURLTagNamesKey", out nint symbol)
            && symbol != 0)
        {
            key = *(nint*)symbol;
        }

        if (key == 0)
        {
            nint literal = CreateNSString("NSURLTagNamesKey");
            if (literal != 0)
                key = Send(literal, sel_registerName("retain"));
        }

        tagNamesKeyCached = key;
        Volatile.Write(ref tagNamesKeyInitialized, 1);
        return key;
    }

    [SupportedOSPlatform("macos")]
    private static nint CreateNSString(string text)
    {
        int byteCount = Encoding.UTF8.GetByteCount(text);
        Span<byte> buffer = byteCount < 512 ? stackalloc byte[byteCount + 1] : new byte[byteCount + 1];
        Encoding.UTF8.GetBytes(text, buffer);
        buffer[byteCount] = 0;
        fixed (byte* ptr = buffer)
            return SendBytes(objc_getClass("NSString"), sel_registerName("stringWithUTF8String:"), ptr);
    }

    [DllImport(OBJC)]
    private static extern nint objc_getClass([MarshalAs(UnmanagedType.LPUTF8Str)] string name);

    [DllImport(OBJC)]
    private static extern nint sel_registerName([MarshalAs(UnmanagedType.LPUTF8Str)] string name);

    [DllImport(OBJC)]
    private static extern nint objc_autoreleasePoolPush();

    [DllImport(OBJC)]
    private static extern void objc_autoreleasePoolPop(nint pool);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint Send(nint receiver, nint selector);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint Send(nint receiver, nint selector, nint a);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint Send(nint receiver, nint selector, nint a, nint b);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint SendIndex(nint receiver, nint selector, nuint index);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nuint SendUInt(nint receiver, nint selector);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint SendBytes(nint receiver, nint selector, byte* bytes);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern void SendVoid(nint receiver, nint selector, nint a);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern byte SendBool(nint receiver, nint selector, nint a);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern byte SendBool(nint receiver, nint selector, nint a, nint b, nint c);
}
