using System.Text;
using Hex.Core;
using Hex.Core.Merge;
using Hex.Dawn;

namespace Hex.Tests;

public sealed class MergeAndDocumentsFixesTests
{
    [Fact]
    public void HexBackups_KeyOf_distinguishes_untitled_names_with_same_alphanumerics()
    {
        string underscore = HexBackups.KeyOf(null, "layout_2");
        string plain = HexBackups.KeyOf(null, "layout2");
        string punctuationOnly = HexBackups.KeyOf(null, "___");

        Assert.NotEqual(underscore, plain);
        Assert.Equal(underscore, HexBackups.KeyOf(null, "layout_2"));
        Assert.False(string.IsNullOrWhiteSpace(punctuationOnly));
        Assert.StartsWith("untitled-", underscore, StringComparison.Ordinal);
    }

    [Fact]
    [Trait("Category", "Integration")]
    public async Task HexDiskWatch_enqueues_before_wake_handles_rename_and_clears_on_dispose()
    {
        string folder = Path.Combine(Path.GetTempPath(), "hex-diskwatch-test-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(folder);
        try
        {
            string file = Path.Combine(folder, "watched.txt");
            string renamed = Path.Combine(folder, "renamed.txt");
            File.WriteAllText(file, "initial");

            using var watch = new HexDiskWatch();
            int wakes = 0;
            watch.Woken = () => Interlocked.Increment(ref wakes);
            watch.Watch([file]);

            watch.EnqueueChanged(file);
            Assert.Equal(1, Volatile.Read(ref wakes));
            watch.EnqueueChanged(file);
            Assert.Equal(1, Volatile.Read(ref wakes));

            // First Settled resets pendingWake and registers the file in waiting.
            Assert.Empty(watch.Settled());
            Assert.True(watch.TryNextSettleSeconds(out _));

            // Subsequent EnqueueChanged must wake again after Settled reset pendingWake.
            watch.EnqueueChanged(file);
            Assert.Equal(2, Volatile.Read(ref wakes));
            Assert.Empty(watch.Settled());

            await Task.Delay(320);
            IReadOnlyList<string> ready = watch.Settled();
            Assert.Single(ready);
            Assert.Equal(Path.GetFullPath(file), ready[0]);

            // Renaming the watched file away should report its OldFullPath.
            File.Move(file, renamed);
            var deadline = DateTime.UtcNow.AddSeconds(3);
            bool sawRenamedOldPath = false;
            while (DateTime.UtcNow < deadline)
            {
                if (watch.Settled().Any(p => string.Equals(p, Path.GetFullPath(file), StringComparison.OrdinalIgnoreCase)))
                {
                    sawRenamedOldPath = true;
                    break;
                }
                await Task.Delay(60);
            }
            Assert.True(sawRenamedOldPath);

            watch.Dispose();
            int wakesAfterDispose = Volatile.Read(ref wakes);
            watch.EnqueueChanged(file);
            Assert.Equal(wakesAfterDispose, Volatile.Read(ref wakes));
            Assert.Empty(watch.Settled());
            Assert.False(watch.TryNextSettleSeconds(out _));
        }
        finally
        {
            Directory.Delete(folder, true);
        }
    }

    [Fact]
    public void DecodeText_preserves_latin1_bytes_without_replacement_and_MatchesDisk_normalizes_nulls()
    {
        string folder = Path.Combine(Path.GetTempPath(), "hex-encoding-test-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(folder);
        try
        {
            string path = Path.Combine(folder, "latin1.txt");
            byte[] original = [0x63, 0x61, 0x66, 0xE9, 0x20, 0x93, 0x68, 0x69, 0x94, 0x0A];
            File.WriteAllBytes(path, original);

            var (text, encoding) = DawnScene.ReadTextAndEncoding(path);
            Assert.DoesNotContain('\uFFFD', text);
            Assert.Equal(Encoding.Latin1, encoding);

            DocumentFile.Write(path, text, encoding);
            Assert.Equal(original, File.ReadAllBytes(path));

            Assert.True(DawnScene.MatchesDisk("ab\0cd", "ab\u2400cd"));
            Assert.False(DawnScene.MatchesDisk("ab\0ce", "ab\u2400cd"));
        }
        finally
        {
            Directory.Delete(folder, true);
        }
    }

    [Fact]
    public void MergeBlock_ApplyEdit_handles_unselected_empty_conflict_and_preserves_clean_deletes()
    {
        var model = MergeModel.FromMarkers("a\n<<<<<<< Mine\nx\n=======\ny\n>>>>>>> Theirs\nb\n");
        var blocks = MergeBlock.From(model);
        int selected = 0;

        // Typing at the start of line 1 (offset 2) targets the unselected empty conflict, not "b\n".
        MergeBlock.ApplyEdit(blocks, 2, 2, "z\n", ref selected);
        Assert.True(blocks[1].Resolved);
        Assert.Equal(1, selected);
        Assert.Equal("a\nz\nb\n", MergeBlock.Join(blocks));

        // Range deletion starting at an empty conflict offset edits the following clean block instead.
        var blocks2 = MergeBlock.From(model);
        selected = 0;
        MergeBlock.ApplyEdit(blocks2, 2, 3, "", ref selected);
        Assert.False(blocks2[1].Resolved);
        Assert.Equal("a\n\n", MergeBlock.Join(blocks2));

        // Adjacent empty conflicts respect selected when selected is at the same offset.
        var adjacent = MergeModel.FromMarkers(
            "a\n<<<<<<< Mine\nx1\n=======\ny1\n>>>>>>> Theirs\n<<<<<<< Mine\nx2\n=======\ny2\n>>>>>>> Theirs\nb\n");
        var adjacentBlocks = MergeBlock.From(adjacent);
        selected = 2;
        MergeBlock.ApplyEdit(adjacentBlocks, 2, 2, "second\n", ref selected);
        Assert.False(adjacentBlocks[1].Resolved);
        Assert.True(adjacentBlocks[2].Resolved);
        Assert.Equal("second\n", adjacentBlocks[2].Text);
    }

    [Fact]
    public void MergeModel_ShowCleanChanges_does_not_skip_hunk_spanning_into_conflict()
    {
        // Clean0 (0..2) and Clean1 (3..5) both differ from basis around a Conflict (BaseLines: ["c"] at 2..3),
        // producing a single coalesced hunk spanning across the conflict boundary.
        string[] basis = ["a", "old1", "c", "old2", "z"];
        IReadOnlyList<MergeRegion> regions =
        [
            new MergeRegion.Clean(["a", "new1"]),
            new MergeRegion.Conflict(["c"], ["mine"], ["theirs"], ["<<<<<<< Mine", "mine", "||||||| Base", "c", "=======", "theirs", ">>>>>>> Theirs"]),
            new MergeRegion.Clean(["new2", "z"]),
        ];

        IReadOnlyList<MergeRegion> annotated = MergeModel.ShowCleanChanges(regions, basis);
        var cleans = annotated.OfType<MergeRegion.Clean>().ToList();
        Assert.Contains(cleans, clean => clean.Lines.SequenceEqual(["new1"]) && clean.BaseLines is not null);
        Assert.Contains(cleans, clean => clean.Lines.SequenceEqual(["new2"]) && clean.BaseLines is not null);
        Assert.Single(annotated.OfType<MergeRegion.Conflict>());
    }

    [Fact]
    public void MergeEditor_ResultStarts_and_AtLine_handle_empty_and_non_terminated_conflicts()
    {
        var model = MergeModel.FromMarkers("a\n<<<<<<< Mine\nx\n=======\ny\n>>>>>>> Theirs\nb\n");
        var blocks = MergeBlock.From(model);
        int[] starts = MergeEditor.ResultStarts(blocks);

        Assert.Equal([0, 1, 1], starts);
        Assert.Equal(0, MergeEditor.AtLine(starts, blocks, 0));
        Assert.Equal(1, MergeEditor.AtLine(starts, blocks, 1));
        Assert.Equal(-1, MergeEditor.AtLine([], 0));

        // Conflict with text missing trailing newline spans both lines.
        blocks[1] = blocks[1] with { Text = "p\nq", Resolved = true };
        int[] noTrailing = MergeEditor.ResultStarts(blocks);
        Assert.Equal([0, 1, 2], noTrailing);
        Assert.Equal(1, MergeEditor.AtLine(noTrailing, blocks, 1));
        Assert.Equal(1, MergeEditor.AtLine(noTrailing, blocks, 2));
    }
}
