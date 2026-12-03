using System.Runtime.InteropServices;

namespace Hex.Core.Photos;

/// <summary>
/// The order Explorer lists a folder's files in, numbers by their value rather than by their characters, so IMG_2 comes
/// before IMG_10. On Windows it is Explorer's own (StrCmpLogicalW), anywhere else <see cref="Natural"/>, which agrees with
/// it on names of letters, digits and dots.
/// </summary>
internal static partial class PhotoOrder
{
    /// <summary>Compares two names (not paths) the way this system's file manager orders them.</summary>
    public static IComparer<string> Names { get; } = OperatingSystem.IsWindows() ? new Logical() : Natural.Instance;

    /// <summary>The order of two paths by their file names, then by the paths themselves so it is total.</summary>
    public static int ComparePaths(string a, string b)
    {
        int byName = Names.Compare(Path.GetFileName(a), Path.GetFileName(b));
        return byName != 0 ? byName : string.CompareOrdinal(a, b);
    }

    /// <summary>
    /// Natural order in managed code: a run of digits against a run of digits by its value (leading zeros aside, the one
    /// with fewer of them first when the values are equal), anything else character by character without case.
    /// </summary>
    public sealed class Natural : IComparer<string>
    {
        public static Natural Instance { get; } = new();

        public int Compare(string? a, string? b)
        {
            if (ReferenceEquals(a, b))
                return 0;
            if (a is null)
                return -1;
            if (b is null)
                return 1;

            int i = 0, j = 0, zeros = 0;
            while (i < a.Length && j < b.Length)
            {
                char x = a[i], y = b[j];
                if (char.IsAsciiDigit(x) && char.IsAsciiDigit(y))
                {
                    int startA = i, startB = j;
                    while (i < a.Length && a[i] == '0')
                        i++;
                    while (j < b.Length && b[j] == '0')
                        j++;
                    int significantA = i, significantB = j;
                    while (i < a.Length && char.IsAsciiDigit(a[i]))
                        i++;
                    while (j < b.Length && char.IsAsciiDigit(b[j]))
                        j++;

                    int lengthA = i - significantA, lengthB = j - significantB;
                    if (lengthA != lengthB)
                        return lengthA < lengthB ? -1 : 1;
                    int digits = string.CompareOrdinal(a, significantA, b, significantB, lengthA);
                    if (digits != 0)
                        return digits < 0 ? -1 : 1;
                    // The same number, the fewer leading zeros first unless something after says otherwise
                    if (zeros == 0)
                        zeros = (significantA - startA).CompareTo(significantB - startB);
                    continue;
                }

                char upperX = char.ToUpperInvariant(x), upperY = char.ToUpperInvariant(y);
                if (upperX != upperY)
                    return upperX < upperY ? -1 : 1;
                i++;
                j++;
            }

            int rest = (a.Length - i).CompareTo(b.Length - j);
            if (rest != 0)
                return rest;
            if (zeros != 0)
                return zeros;
            int cased = string.CompareOrdinal(a, b);
            return cased == 0 ? 0 : cased < 0 ? -1 : 1;
        }
    }

    // Explorer's own order, with the managed one breaking its ties so the order is total
    private sealed class Logical : IComparer<string>
    {
        public int Compare(string? a, string? b)
        {
            if (ReferenceEquals(a, b))
                return 0;
            if (a is null)
                return -1;
            if (b is null)
                return 1;
            int logical = StrCmpLogicalW(a, b);
            return logical != 0 ? logical : Natural.Instance.Compare(a, b);
        }
    }

    [LibraryImport("shlwapi.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial int StrCmpLogicalW(string a, string b);
}
