using Hex.Core.Photos;

namespace Hex.Tests;

/// <summary>The pictures of a folder Hex Photos walks: in order, stopping at the ends, and kept right as files come and go.</summary>
public sealed class PhotoFolderTests
{
    private static readonly string Root = Path.Combine(Path.GetTempPath(), "photos");

    private static string At(string name) => Path.Combine(Root, name);

    private static PhotoFolder Made(string show, params string[] names)
    {
        var folder = new PhotoFolder(Root);
        folder.Arrange(names.Select(At), At(show));
        return folder;
    }

    [Fact]
    public void OnlyPicturesAreListedInOrderWithTheOneAskedForShown()
    {
        PhotoFolder folder = Made("b10.jpg", "b10.jpg", "notes.txt", "b2.png", "a.gif", "code.cs");
        Assert.Equal([At("a.gif"), At("b2.png"), At("b10.jpg")], folder.Files);
        Assert.Equal(At("b10.jpg"), folder.Current);
        Assert.Equal((3, 3), folder.Place);
    }

    [Fact]
    public void APictureTheScanMissedIsPutInItsPlace()
    {
        PhotoFolder folder = Made("new.jpg", "a.jpg", "z.jpg");
        Assert.Equal([At("a.jpg"), At("new.jpg"), At("z.jpg")], folder.Files);
        Assert.Equal(1, folder.Index);
    }

    [Fact]
    public void WalkingStopsAtEitherEnd()
    {
        PhotoFolder folder = Made("1.jpg", "1.jpg", "2.jpg", "3.jpg");
        Assert.False(folder.Step(-1));
        Assert.Equal(0, folder.Index);
        Assert.True(folder.Step(1));
        Assert.True(folder.Step(1));
        Assert.False(folder.Step(1));
        Assert.Equal(At("3.jpg"), folder.Current);

        // Several at once stop at the end rather than not going
        Assert.True(folder.Step(-10));
        Assert.Equal(0, folder.Index);
        Assert.True(folder.Last());
        Assert.False(folder.Last());
        Assert.True(folder.First());
        Assert.False(folder.Go(7));
    }

    [Fact]
    public void DeletingTheOneShownShowsTheNextOrTheOneBeforeAtTheEnd()
    {
        PhotoFolder folder = Made("2.jpg", "1.jpg", "2.jpg", "3.jpg");
        Assert.True(folder.Removed(At("2.jpg")));
        Assert.Equal(At("3.jpg"), folder.Current);

        Assert.True(folder.Removed(At("3.jpg")));
        Assert.Equal(At("1.jpg"), folder.Current);

        Assert.False(folder.Removed(At("missing.jpg")));
        Assert.True(folder.Removed(At("1.jpg")));
        Assert.Equal(-1, folder.Index);
        Assert.Null(folder.Current);
    }

    [Fact]
    public void FilesComingAndGoingKeepTheOneShown()
    {
        PhotoFolder folder = Made("5.jpg", "3.jpg", "5.jpg", "9.jpg");
        Assert.True(folder.Removed(At("3.jpg")));
        Assert.Equal(At("5.jpg"), folder.Current);

        Assert.True(folder.Added(At("1.jpg")));
        Assert.True(folder.Added(At("7.jpg")));
        Assert.False(folder.Added(At("7.jpg")));
        Assert.False(folder.Added(At("readme.md")));
        Assert.Equal([At("1.jpg"), At("5.jpg"), At("7.jpg"), At("9.jpg")], folder.Files);
        Assert.Equal(At("5.jpg"), folder.Current);
    }

    [Fact]
    public void RenamingTheOneShownKeepsItShownInItsNewPlace()
    {
        PhotoFolder folder = Made("b.jpg", "a.jpg", "b.jpg", "c.jpg");
        Assert.True(folder.Renamed(At("b.jpg"), At("z.jpg")));
        Assert.Equal(At("z.jpg"), folder.Current);
        Assert.Equal([At("a.jpg"), At("c.jpg"), At("z.jpg")], folder.Files);

        // Renamed into something that isn't a picture, it goes
        Assert.True(folder.Renamed(At("a.jpg"), At("a.txt")));
        Assert.Equal([At("c.jpg"), At("z.jpg")], folder.Files);
        Assert.Equal(At("z.jpg"), folder.Current);
    }

    [Fact]
    public void WhatIsDecodedAheadIsTheWayTheWalkIsGoingFirst()
    {
        PhotoFolder folder = Made("4.jpg", "1.jpg", "2.jpg", "3.jpg", "4.jpg", "5.jpg", "6.jpg");
        Assert.Equal([4, 2, 5, 1], folder.Around(2, 2));

        Assert.True(folder.Step(-1));
        Assert.Equal([1, 3, 0, 4], folder.Around(2, 2));
        Assert.Equal([1, 3, 0], folder.Around(2, 1));

        folder.First();
        Assert.Equal([1, 2], folder.Around(2, 2));
    }

    [Fact]
    public void ARescanWithoutTheOneShownShowsTheOneInItsPlace()
    {
        PhotoFolder folder = Made("2.jpg", "1.jpg", "2.jpg", "3.jpg");
        folder.Arrange([At("1.jpg"), At("3.jpg")]);
        Assert.Equal(At("3.jpg"), folder.Current);
    }

    [Fact]
    public void TheWatchersChangesArePutToTheList()
    {
        PhotoFolder folder = Made("a.jpg", "a.jpg", "b.jpg");
        List<string> rewritten = [];
        Assert.True(PhotoFolderWatch.Apply(folder, new PhotoFolderWatch.Change(WatcherChangeTypes.Created, At("c.jpg")), rewritten));
        Assert.True(PhotoFolderWatch.Apply(folder, new PhotoFolderWatch.Change(WatcherChangeTypes.Deleted, At("b.jpg")), rewritten));
        Assert.True(PhotoFolderWatch.Apply(folder, new PhotoFolderWatch.Change(WatcherChangeTypes.Renamed, At("d.jpg"), At("c.jpg")), rewritten));
        Assert.True(PhotoFolderWatch.Apply(folder, new PhotoFolderWatch.Change(WatcherChangeTypes.Changed, At("a.jpg")), rewritten));
        Assert.False(PhotoFolderWatch.Apply(folder, new PhotoFolderWatch.Change(WatcherChangeTypes.Changed, At("other.txt")), rewritten));
        Assert.Equal([At("a.jpg"), At("d.jpg")], folder.Files);
        Assert.Equal([At("a.jpg")], rewritten);
    }

    [Fact]
    public void AFolderOnDiskIsReadWithoutItsHiddenFiles()
    {
        string folder = Path.Combine(Path.GetTempPath(), "hex-photo-folder-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(folder);
        try
        {
            foreach (string name in (string[])["b.jpg", "a10.png", "a9.png", "notes.txt", "hidden.jpg"])
                File.WriteAllBytes(Path.Combine(folder, name), [1]);
            Directory.CreateDirectory(Path.Combine(folder, "sub.jpg"));
            if (OperatingSystem.IsWindows())
                File.SetAttributes(Path.Combine(folder, "hidden.jpg"), FileAttributes.Hidden);

            PhotoFolder photos = PhotoFolder.Of(Path.Combine(folder, "b.jpg"));
            string[] expected = OperatingSystem.IsWindows() ? ["a9.png", "a10.png", "b.jpg"] : ["a9.png", "a10.png", "b.jpg", "hidden.jpg"];
            Assert.Equal(expected, photos.Files.Select(file => Path.GetFileName(file)));
            Assert.Equal("b.jpg", Path.GetFileName(photos.Current));
        }
        finally
        {
            foreach (string file in Directory.EnumerateFiles(folder))
                File.SetAttributes(file, FileAttributes.Normal);
            Directory.Delete(folder, recursive: true);
        }
    }
}
