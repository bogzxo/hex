using Hex.Core.Git;

namespace Hex.Core.Merge;

internal enum MergeChoice { Unresolved, Mine, Theirs, BothMineFirst, BothTheirsFirst, Custom }

internal readonly record struct MergeResolution(MergeChoice Choice, IReadOnlyList<string>? Lines = null);

internal abstract record MergeRegion
{
    public sealed record Clean(IReadOnlyList<string> Lines, IReadOnlyList<string>? BaseLines = null) : MergeRegion;

    public sealed record Conflict(IReadOnlyList<string>? BaseLines, IReadOnlyList<string> MineLines,
        IReadOnlyList<string> TheirsLines, IReadOnlyList<string> MarkedLines) : MergeRegion
    {
        public MergeResolution Resolution { get; set; }

        internal IReadOnlyList<string> OutputLines() => Resolution.Choice switch
        {
            MergeChoice.Unresolved => MarkedLines,
            MergeChoice.Mine => MineLines,
            MergeChoice.Theirs => TheirsLines,
            MergeChoice.BothMineFirst => [.. MineLines, .. TheirsLines],
            MergeChoice.BothTheirsFirst => [.. TheirsLines, .. MineLines],
            MergeChoice.Custom => Resolution.Lines ?? [],
            _ => throw new ArgumentOutOfRangeException(nameof(Resolution)),
        };
    }
}

internal sealed record MergeBinarySides(byte[] Base, byte[] Mine, byte[] Theirs);

internal sealed record MergeOriginals(string[]? Base, string[] Mine, string[] Theirs);

/// <summary>The text and choices shared by any source of a three-way merge or conflict markers.</summary>
internal sealed class MergeModel
{
    private readonly string encoding;
    private readonly string? originalText;

    private MergeModel(IReadOnlyList<MergeRegion> regions, string lineEnding, bool finalNewline, string encoding,
        MergeBinarySides? binarySides = null, MergeOriginals? originals = null, string? originalText = null)
    {
        this.originalText = originalText;
        Regions = regions;
        LineEnding = lineEnding;
        HasFinalNewline = finalNewline;
        this.encoding = encoding;
        BinarySides = binarySides;
        Originals = originals;
        Conflicts = regions.OfType<MergeRegion.Conflict>().ToArray();
    }

    public IReadOnlyList<MergeRegion> Regions { get; }

    public IReadOnlyList<MergeRegion.Conflict> Conflicts { get; }

    public int ConflictCount => Conflicts.Count;

    public int UnresolvedCount => Conflicts.Count(conflict => conflict.Resolution.Choice == MergeChoice.Unresolved);

    public string LineEnding { get; }

    public bool HasFinalNewline { get; }

    public MergeBinarySides? BinarySides { get; }

    public MergeOriginals? Originals { get; }

    public bool IsBinary => BinarySides is not null;

    public static async Task<MergeModel> FromThree(byte[] @base, byte[] mine, byte[] theirs, CancellationToken cancel = default)
    {
        if (await HexLinkMerge.TryTextAsync(@base, mine, theirs, cancel) is not { } merged
            || HexLinkFiles.Decode(merged.Bytes) is not { } draft
            || HexLinkFiles.Decode(mine) is not { } original)
            return Binary(@base, mine, theirs);

        IReadOnlyList<MergeRegion> regions = merged.Clean ? [new MergeRegion.Clean(Lines(draft.Text))] : RegionsFromMarkers(draft.Text);
        // If Git reports a conflict, keep a side choice available even if the draft's markers cannot be read.
        if (!merged.Clean && !regions.Any(region => region is MergeRegion.Conflict))
            return Binary(@base, mine, theirs);
        string[]? baseLines = HexLinkFiles.Decode(@base) is { } baseline ? Lines(baseline.Text) : null;
        if (baseLines is not null)
            regions = ShowCleanChanges(regions, baseLines);
        MergeOriginals? sources = HexLinkFiles.Decode(theirs) is { } incoming
            ? new(baseLines, Lines(original.Text), Lines(incoming.Text)) : null;
        return new(regions, Ending(original.Text), EndsWithNewline(original.Text), original.Encoding, originals: sources, originalText: original.Text);
    }

    public static MergeModel FromTwo(byte[] mine, byte[] theirs)
    {
        if (HexLinkFiles.Decode(mine) is not { } local || HexLinkFiles.Decode(theirs) is not { } remote)
            return Binary([], mine, theirs);
        string[] ours = Lines(local.Text), other = Lines(remote.Text);

        // With no base to say who changed what, the two files are compared with each other: the lines they share are clean
        // and every place they differ is a conflict of its own, not the whole of both files as one.
        var regions = new List<MergeRegion>();
        int at = 0;
        foreach (GitHunk hunk in GitLineDiff.Diff(ours, other))
        {
            if (at < hunk.OldStart)
                regions.Add(new MergeRegion.Clean(ours[at..hunk.OldStart]));
            string[] mineLines = ours[hunk.OldStart..(hunk.OldStart + hunk.OldCount)];
            string[] theirsLines = other[hunk.NewStart..(hunk.NewStart + hunk.NewCount)];
            regions.Add(new MergeRegion.Conflict(null, mineLines, theirsLines,
                ["<<<<<<< Mine", .. mineLines, "=======", .. theirsLines, ">>>>>>> Theirs"]));
            at = hunk.OldStart + hunk.OldCount;
        }

        if (at < ours.Length || regions.Count == 0)
            regions.Add(new MergeRegion.Clean(ours[at..]));
        return new(regions, Ending(local.Text), EndsWithNewline(local.Text), local.Encoding, originals: new(null, ours, other), originalText: local.Text);
    }

    public static MergeModel FromMarkers(string text, string encoding = "utf-8") =>
        new(RegionsFromMarkers(text), Ending(text), EndsWithNewline(text), encoding, originalText: text);

    public static MergeModel Binary(byte[] @base, byte[] mine, byte[] theirs) =>
        new([], "\n", false, "utf-8", new(@base, mine, theirs));

    /// <summary>Render the result, keeping the original markers for each still-unresolved conflict.</summary>
    public string ToText()
    {
        if (IsBinary)
            throw new InvalidOperationException("Choose a side for a binary merge.");

        var lines = new List<string>();
        foreach (MergeRegion region in Regions)
            lines.AddRange(region is MergeRegion.Clean clean ? clean.Lines : ((MergeRegion.Conflict)region).OutputLines());

        return lines.Count == 0 ? "" : string.Join(LineEnding, lines) + (HasFinalNewline ? LineEnding : "");
    }

    public byte[] ToBytes() => EncodeResult(ToText());

    public byte[] EncodeResult(string edited)
    {
        string text = edited.ReplaceLineEndings("\n");
        if (text.Length > 0 && HasFinalNewline != EndsWithNewline(text))
            text = HasFinalNewline ? text + "\n" : text[..^1];
        // A file that mixed CRLF and LF keeps each line's own ending, new lines take a neighbour's.
        text = originalText is { } original && original.Contains("\r\n", StringComparison.Ordinal)
            ? DocumentFile.WithLineEndings(text, original, true, true)
            : text.ReplaceLineEndings(LineEnding);
        return HexLinkFiles.Encode(text, encoding)
            ?? throw new InvalidOperationException($"The merge encoding '{encoding}' is unsupported.");
    }

    // Replacing conflicts with their base aligns already-applied changes against the original file.
    internal static IReadOnlyList<MergeRegion> ShowCleanChanges(IReadOnlyList<MergeRegion> regions, string[] basis)
    {
        string[] cleanProjection = [.. regions.SelectMany(region => region is MergeRegion.Clean clean
            ? clean.Lines : ((MergeRegion.Conflict)region).BaseLines ?? [])];
        List<GitHunk> hunks = GitLineDiff.Diff(basis, cleanProjection);
        if (hunks.Count == 0)
            return regions;

        var result = new List<MergeRegion>();
        int offset = 0, hunkAt = 0;
        foreach (MergeRegion region in regions)
        {
            if (region is MergeRegion.Conflict conflict)
            {
                result.Add(conflict);
                offset += conflict.BaseLines?.Count ?? 0;
                continue;
            }
            string[] lines = [.. ((MergeRegion.Clean)region).Lines];
            int end = offset + lines.Length, at = offset;
            while (hunkAt < hunks.Count && (hunks[hunkAt].NewCount == 0
                ? hunks[hunkAt].NewStart < offset
                : hunks[hunkAt].NewStart + hunks[hunkAt].NewCount <= offset))
                hunkAt++;
            while (hunkAt < hunks.Count && (hunks[hunkAt].NewCount == 0
                ? hunks[hunkAt].NewStart <= end
                : hunks[hunkAt].NewStart < end))
            {
                GitHunk hunk = hunks[hunkAt];
                int after = hunk.NewStart + hunk.NewCount;
                int clipStart = Math.Max(at, hunk.NewStart);
                int clipEnd = Math.Min(end, after);
                if (at < clipStart)
                    result.Add(new MergeRegion.Clean(lines[(at - offset)..(clipStart - offset)]));
                int leftTrim = clipStart - hunk.NewStart;
                int rightTrim = after - clipEnd;
                int oldStart = Math.Min(hunk.OldStart + hunk.OldCount, hunk.OldStart + leftTrim);
                int oldEnd = Math.Max(oldStart, hunk.OldStart + hunk.OldCount - rightTrim);
                result.Add(new MergeRegion.Clean(lines[(clipStart - offset)..(clipEnd - offset)],
                    basis[oldStart..oldEnd]));
                at = clipEnd;
                if (after > end)
                    break;
                hunkAt++;
            }
            if (at < end || lines.Length == 0 && result.Count == 0)
                result.Add(new MergeRegion.Clean(lines[(at - offset)..]));
            offset = end;
        }
        return result;
    }

    internal static void AlignStarts(IReadOnlyList<string> before, IReadOnlyList<string> after, Span<int> starts)
    {
        List<GitHunk> hunks = GitLineDiff.Diff(before, after);
        int at = 0, delta = 0;
        for (int i = 0; i < starts.Length; i++)
        {
            int line = starts[i];
            while (at < hunks.Count && hunks[at].OldStart + hunks[at].OldCount <= line)
            {
                delta += hunks[at].NewCount - hunks[at].OldCount;
                at++;
            }

            starts[i] = at < hunks.Count && line >= hunks[at].OldStart ? hunks[at].NewStart : line + delta;
        }
    }

    internal static string[] Lines(string text) => text.Length == 0 ? [] : GitLineDiff.Lines(text.ReplaceLineEndings("\n"));

    private static IReadOnlyList<MergeRegion> RegionsFromMarkers(string text)
    {
        string[] lines = Lines(text);
        var regions = new List<MergeRegion>();
        int start = 0;
        foreach (GitConflict conflict in GitConflicts.Find(lines))
        {
            if (start < conflict.Start)
                regions.Add(new MergeRegion.Clean(lines[start..conflict.Start]));
            start = conflict.End + 1;
            regions.Add(new MergeRegion.Conflict(conflict.Base < 0 ? null : lines[(conflict.Base + 1)..conflict.Middle],
                lines[(conflict.Start + 1)..conflict.CurrentEnd], lines[(conflict.Middle + 1)..conflict.End],
                lines[conflict.Start..start]));
        }

        if (start < lines.Length || regions.Count == 0)
            regions.Add(new MergeRegion.Clean(lines[start..]));
        return regions;
    }

    private static string Ending(string text) => HexLinkFiles.Eol(text) switch
    {
        "crlf" => "\r\n",
        "cr" => "\r",
        _ => "\n",
    };

    private static bool EndsWithNewline(string text) => text.EndsWith('\n') || text.EndsWith('\r');
}
