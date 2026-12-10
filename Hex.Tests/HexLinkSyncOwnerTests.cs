using Hex.Core;
using Hex.Dawn;
using Hex.Module.Link;

namespace Hex.Tests;

[Trait("Category", "Integration")]
public sealed class HexLinkSyncOwnerTests
{
    [Fact]
    public void Matching_pins_give_the_bound_folder_one_sync_owner()
    {
        string owner = HexLinkTestKit.DeviceA.Id;
        string follower = HexLinkTestKit.DeviceB.Id;
        var pin = new HexLinkAuthority(owner, 2);

        Assert.Null(LinkController.LinkBoundSyncOwner(owner, null, null));
        Assert.True(LinkController.LinkBoundSyncOwner(owner, pin, pin));
        Assert.False(LinkController.LinkBoundSyncOwner(follower, pin, pin));
        Assert.False(LinkController.LinkBoundSyncOwner(owner, pin, pin with { Epoch = 1 }));
        Assert.False(LinkController.LinkBoundSyncOwner(owner, pin, pin with { DeviceId = follower }));
        Assert.False(LinkController.LinkBoundSyncOwner(owner, null, pin));
        Assert.False(LinkController.LinkBoundSyncOwner(owner, pin, null));
    }
}
