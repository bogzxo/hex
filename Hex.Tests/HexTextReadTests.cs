using System.Reflection;

using Hex.Shell;

namespace Hex.Tests;

// Alone, after the rest: it empties the texts for a moment, and a test beside it would read them empty
[CollectionDefinition("HexTextRead", DisableParallelization = true)]
public sealed class HexTextReadCollection;

/// <summary>
/// The texts read once, whoever asks first. Read with the flag set before the texts were in, a thread asking at the same
/// moment as the first went on with none, and a static catalog made on it kept every row's name as its key with an @ in
/// front for the rest of the run (a test that failed in a batch and passed alone).
/// </summary>
[Collection("HexTextRead")]
public sealed class HexTextReadTests
{
    [Fact]
    public void Threads_asking_for_the_texts_at_once_all_get_them()
    {
        FieldInfo read = typeof(HexText).GetField("read", BindingFlags.NonPublic | BindingFlags.Static)!;
        FieldInfo strings = typeof(HexText).GetField("strings", BindingFlags.NonPublic | BindingFlags.Static)!;
        Assert.NotEmpty(HexText.Strings);

        for (int round = 0; round < 20; round++)
        {
            // As the run starts: nothing read yet, and many asking at once
            read.SetValue(null, false);
            strings.SetValue(null, System.Collections.ObjectModel.ReadOnlyDictionary<string, string>.Empty);
            using var start = new Barrier(8);
            int[] counts = new int[8];
            Parallel.For(0, 8, new ParallelOptions { MaxDegreeOfParallelism = 8 }, i =>
            {
                start.SignalAndWait();
                counts[i] = HexText.Strings.Count;
            });

            Assert.All(counts, count => Assert.True(count > 0, $"round {round}: a thread got no texts"));
            Assert.DoesNotContain('@', HexText.Get("settings_catalog.photos_default_app_title"));
        }
    }
}
