using Hex.Core.Photos;

namespace Hex.Tests;

/// <summary>Which starts of Hex.exe are Hex Photos, read off the command line before anything of Dawn's is made.</summary>
public sealed class PhotoLaunchTests
{
    private static readonly string Here = Path.Combine(Path.GetTempPath(), "launch");

    private static PhotoLaunch? Parse(bool moduleOn, params string[] args) =>
        PhotoLaunch.Parse(args, Here, moduleOn, exists: path => !path.Contains("missing", StringComparison.Ordinal));

    [Fact]
    public void PhotoSaidOutrightIsHexPhotosWhateverTheModule()
    {
        PhotoLaunch? launch = Parse(false, "--photo", "holiday.jpg");
        Assert.NotNull(launch);
        Assert.Equal(Path.Combine(Here, "holiday.jpg"), launch.Picture);
        Assert.True(launch.Explicit);
        Assert.False(launch.Window);
        Assert.Empty(launch.Rest);

        PhotoLaunch? quoted = Parse(true, "--window", "--photo", "\"C:\\pictures\\a b.png\"");
        Assert.NotNull(quoted);
        Assert.True(quoted.Window);
        Assert.Equal(["--window"], quoted.Rest);
    }

    [Fact]
    public void PhotoWithNothingAfterItIsNoLaunch()
    {
        Assert.Null(Parse(true, "--photo"));
        Assert.Null(Parse(true, "--photo", "--window"));
    }

    [Fact]
    public void APictureOnItsOwnIsHexPhotosWhileTheModuleIsOn()
    {
        PhotoLaunch? launch = Parse(true, "cat.jpeg");
        Assert.NotNull(launch);
        Assert.False(launch.Explicit);
        Assert.Equal(Path.Combine(Here, "cat.jpeg"), launch.Picture);

        Assert.Null(Parse(false, "cat.jpeg"));
    }

    [Fact]
    public void APictureAmongOtherThingsIsDawns()
    {
        Assert.Null(Parse(true, "cat.png", "Program.cs"));
        Assert.Null(Parse(true, "cat.png", "--folder", "src"));
        Assert.Null(Parse(true, "--dusk", "cat.png"));
        Assert.Null(Parse(true, "missing.png"));
        Assert.Null(Parse(true));
        Assert.Null(Parse(true, "--window"));
    }

    [Fact]
    public void TheOptionsHexPhotosTakesGoWithIt()
    {
        PhotoLaunch? launch = Parse(true, "a.jpg", "b.jpg", "--window", "--size", "800x600");
        Assert.NotNull(launch);
        Assert.Equal(Path.Combine(Here, "a.jpg"), launch.Picture);
        Assert.True(launch.Window);
        Assert.Equal(["--window", "--size", "800x600"], launch.Rest);
    }

    [Fact]
    public void ThePipesLineCarriesThePicture()
    {
        string picture = Path.Combine(Here, "odd|name.jpg");
        Assert.Equal(picture, PhotoLaunch.PictureOf(PhotoLaunch.Line(picture)));
        Assert.Null(PhotoLaunch.PictureOf(PhotoLaunch.SHOW));
        Assert.Null(PhotoLaunch.PictureOf(PhotoLaunch.PING));
        Assert.Null(PhotoLaunch.PictureOf("photo|"));
        // Its own pipe, never Dawn's, unless a test run names another (a shell that started a test Hex Photos keeps it)
        if (string.IsNullOrEmpty(System.Environment.GetEnvironmentVariable("HEX_PHOTOS_PIPE")))
            Assert.StartsWith("horizon-hex-photos-", PhotoLaunch.Pipe, StringComparison.Ordinal);
    }
}
