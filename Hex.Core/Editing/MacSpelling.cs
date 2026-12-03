using System.Runtime.InteropServices;
using System.Runtime.Versioning;

using Horizon.Platform;

namespace Hex.Core;

/// <summary>Checks Hex's prose with the system spelling dictionaries, preserving UTF-16 editor offsets.</summary>
internal sealed unsafe partial class MacSpelling : ISpellChecker
{
    private const string ObjC = "/usr/lib/libobjc.A.dylib";
    private const int MaxSuggestions = 8;

    public bool IsAvailable => OperatingSystem.IsMacOS() && PlatformMacServices.IsSupported;

    public SpellingResult Check(string language, IReadOnlyList<SpellingLine> lines, CancellationToken cancel)
    {
        return PlatformMacServices.InvokeOnMain(() => OperatingSystem.IsMacOS()
            ? CheckOnMain(language, lines, cancel) : null) ?? new(null, []);
    }

    public IReadOnlyList<string> Suggest(string word, string language) =>
        Check(language, [new(0, word)], CancellationToken.None).Issues is [{ } issue, ..] ? issue.Suggestions : [];

    public void Learn(string word)
    {
        if (OperatingSystem.IsMacOS() && !string.IsNullOrWhiteSpace(word))
            PlatformMacServices.InvokeOnMain(() =>
            {
                nint pool = objc_autoreleasePoolPush();
                try
                {
                    SendVoid(Checker(), sel_registerName("learnWord:"), NativeString(word));
                    return true;
                }
                finally
                {
                    objc_autoreleasePoolPop(pool);
                }
            });
    }

    // Hex keeps its own ignore list per editor. The shared macOS dictionary uses the default document tag.
    public void Ignore(string word) { }

    [SupportedOSPlatform("macos")]
    private static SpellingResult CheckOnMain(string language, IReadOnlyList<SpellingLine> lines, CancellationToken cancel)
    {
        nint pool = objc_autoreleasePoolPush();
        try
        {
            nint checker = Checker();
            if (checker == 0 || SelectLanguage(language, checker) is not { } selected)
                return new(null, []);

            nint nativeLanguage = NativeString(selected);
            nint check = sel_registerName("checkSpellingOfString:startingAt:language:wrap:inSpellDocumentWithTag:wordCount:");
            nint guesses = sel_registerName("guessesForWordRange:inString:language:inSpellDocumentWithTag:");
            var issues = new List<SpellingIssue>();
            foreach (SpellingLine line in lines)
            {
                cancel.ThrowIfCancellationRequested();
                if (line.Text.Length is 0 or > HexSpelling.MaxLineLength || string.IsNullOrWhiteSpace(line.Text))
                    continue;

                nint text = NativeString(line.Text);
                for (int start = 0; start < line.Text.Length;)
                {
                    cancel.ThrowIfCancellationRequested();
                    Range range = CheckRange(checker, check, text, start, nativeLanguage, 0, 0, 0);
                    if (range.Length == 0 || range.Location < (nuint)start ||
                        range.Location >= (nuint)line.Text.Length || range.Length > (nuint)line.Text.Length - range.Location)
                        break;

                    int column = (int)range.Location;
                    start = column + (int)range.Length;
                    nint suggested = Guess(checker, guesses, range, text, nativeLanguage, 0);
                    issues.Add(new(line.Number, column, (int)range.Length, line.Text[column..start], ReadStrings(suggested, MaxSuggestions)));
                }
            }
            return new(selected.Replace('_', '-'), issues);
        }
        finally
        {
            objc_autoreleasePoolPop(pool);
        }
    }

    [SupportedOSPlatform("macos")]
    private static string? SelectLanguage(string requested, nint checker)
    {
        if (requested.Length == 0)
            return ManagedString(Send(checker, sel_registerName("language")));

        List<string> available = ReadStrings(Send(checker, sel_registerName("availableLanguages")), int.MaxValue);
        string wanted = requested.Replace('_', '-');
        string? parent = null;
        int separator = wanted.IndexOf('-');
        ReadOnlySpan<char> primary = separator < 0 ? wanted : wanted.AsSpan(0, separator);
        foreach (string candidate in available)
        {
            string tag = candidate.Replace('_', '-');
            if (string.Equals(tag, wanted, StringComparison.OrdinalIgnoreCase))
                return candidate;
            if (primary.Equals(tag, StringComparison.OrdinalIgnoreCase))
                parent = candidate;
        }
        return parent;
    }

    [SupportedOSPlatform("macos")]
    private static List<string> ReadStrings(nint array, int limit)
    {
        int count = (int)Math.Min((nuint)limit, SendCount(array, sel_registerName("count")));
        var result = new List<string>(count);
        nint at = sel_registerName("objectAtIndex:");
        for (int i = 0; i < count; i++)
            if (ManagedString(Send(array, at, i)) is { Length: > 0 } value)
                result.Add(value);
        return result;
    }

    private static nint Checker() => Send(objc_getClass("NSSpellChecker"), sel_registerName("sharedSpellChecker"));
    private static nint NativeString(string text)
    {
        fixed (char* characters = text)
            return StringWithCharacters(objc_getClass("NSString"), sel_registerName("stringWithCharacters:length:"), characters, (nuint)text.Length);
    }
    private static string? ManagedString(nint value) => Marshal.PtrToStringUTF8(Send(value, sel_registerName("UTF8String")));

    [StructLayout(LayoutKind.Sequential)]
    private readonly struct Range
    {
        public readonly nuint Location, Length;
    }

    [LibraryImport(ObjC, StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint objc_getClass(string name);

    [LibraryImport(ObjC, StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint sel_registerName(string name);
    [DllImport(ObjC)] private static extern nint objc_autoreleasePoolPush();
    [DllImport(ObjC)] private static extern void objc_autoreleasePoolPop(nint pool);
    [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern nint Send(nint receiver, nint selector);
    [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern nint Send(nint receiver, nint selector, nint argument);
    [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern nuint SendCount(nint receiver, nint selector);
    [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern void SendVoid(nint receiver, nint selector, nint argument);
    [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern nint StringWithCharacters(nint receiver, nint selector, char* characters, nuint length);
    [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern Range CheckRange(nint receiver, nint selector, nint text, nint start, nint language, byte wrap, nint tag, nint count);
    [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern nint Guess(nint receiver, nint selector, Range range, nint text, nint language, nint tag);
}
