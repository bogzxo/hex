using System.Numerics;

using Hex.Platform;
using Hex.Shell;

using Horizon.Core;

namespace Hex.Tests;

public sealed class HexAppHostTests
{
    [Fact]
    public void A_forwarded_launch_stops_routing_before_initializing_the_process()
    {
        List<string> steps = [];
        string[] arguments = ["--photo", "photo.png"];

        var first = new HexAppSpec<string[]>("First", HexAppIdentity.Photos, "icon", Vector3.Zero,
            "unused.log", default, args =>
            {
                Assert.Same(arguments, args.Arguments);
                steps.Add("first");
                return null;
            }, _ => throw new InvalidOperationException());
        var second = new HexAppSpec<string[]>("Second", HexAppIdentity.Photos, "icon", Vector3.Zero,
            "unused.log", default, args => args.Arguments, _ => throw new InvalidOperationException(),
            launch =>
            {
                Assert.Same(arguments, launch);
                steps.Add("forwarded");
                return true;
            }, HexMode.Dawn);

        HexAppHost.Run(new(arguments, null), [() => first, () => second, () => throw new InvalidOperationException()],
            _ => throw new InvalidOperationException());

        Assert.Equal(new[] { "first", "forwarded" }, steps);
    }

    [Fact]
    public void The_window_uses_the_face_identity_and_launch_options()
    {
        var identity = new HexAppIdentity("bogzxo.Hex.TestFace", "hex-test-face", "Hex Test Face");
        var face = new HexAppSpec<string[]>("Test Face", identity, "icon", Vector3.Zero,
            "unused.log", default, args => args.Arguments, _ => { });

        var size = new Vector2(1100, 720);
        var engine = HexAppHost.Configuration(face, new(true, RunMode.Game, size, StartHidden: true, FastFrames: true));

        Assert.False(engine.Gamepads);
        Assert.Equal("Test Face", engine.WindowConfiguration.WindowTitle);
        Assert.Equal("icon", engine.WindowConfiguration.WindowIcon);
        Assert.Equal(HexIdentity.WindowIdOf(identity), engine.WindowConfiguration.AppId);
        Assert.Equal(RunMode.Game, engine.WindowConfiguration.Mode);
        Assert.Equal(size, engine.WindowConfiguration.WindowSize);
        Assert.True(engine.WindowConfiguration.StartHidden);
        Assert.True(engine.WindowConfiguration.CustomFrame);
        Assert.False(engine.WindowConfiguration.Maximized);
        Assert.False(engine.WindowConfiguration.ScaleToDisplay);
        Assert.Equal(240.0, engine.WindowConfiguration.FramesPerSecond);
        Assert.Equal(120.0, engine.WindowConfiguration.UpdatesPerSecond);
    }

    [Theory]
    [InlineData("", "bogzxo.Hex.Photos", "hex-photos")]
    [InlineData("Dev", "bogzxo.Hex.Photos.Dev", "hex-photos-dev")]
    [InlineData("Debug", "bogzxo.Hex.Photos.Debug", "hex-photos-debug")]
    public void Build_suffixes_preserve_the_existing_platform_identifiers(string suffix, string appId, string windowId)
    {
        Assert.Equal(appId, HexAppIdentity.Photos.AppIdFor(suffix));
        Assert.Equal(windowId, HexAppIdentity.Photos.WindowIdFor(suffix));
    }
}
