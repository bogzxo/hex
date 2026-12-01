using Hex.Core.Photos;

namespace Hex.Tests;

/// <summary>Hex Photos walks a folder in the order Explorer lists it, numbers by their value.</summary>
public sealed class PhotoOrderTests
{
    [Fact]
    public void NaturalOrderTakesNumbersByTheirValue()
    {
        string[] names = ["img10.jpg", "img2.jpg", "Img1.jpg", "img1a.jpg", "a.jpg", "img002.jpg"];
        Array.Sort(names, PhotoOrder.Natural.Instance);
        Assert.Equal(["a.jpg", "Img1.jpg", "img1a.jpg", "img2.jpg", "img002.jpg", "img10.jpg"], names);
    }

    [Fact]
    public void NaturalOrderCopesWithNumbersTooBigForAnyInteger()
    {
        var order = PhotoOrder.Natural.Instance;
        Assert.True(order.Compare("a99999999999999999999", "a100000000000000000000") < 0);
        Assert.True(order.Compare("a100000000000000000000", "a99999999999999999999") > 0);
        Assert.Equal(0, order.Compare("same", "same"));
        Assert.True(order.Compare(null, "a") < 0);
        Assert.True(order.Compare("a", null) > 0);
        // Case only breaks a tie, it never comes before the letters
        Assert.True(order.Compare("B.jpg", "a.jpg") > 0);
        Assert.NotEqual(0, order.Compare("A.jpg", "a.jpg"));
    }

    [Fact]
    public void TheSystemsOrderAgreesOnPlainNames()
    {
        string[] names = ["photo 10.jpg", "photo 9.jpg", "Photo 1.jpg", "photo 100.jpg", "photo 2.png"];
        Array.Sort(names, PhotoOrder.Names);
        Assert.Equal(["Photo 1.jpg", "photo 2.png", "photo 9.jpg", "photo 10.jpg", "photo 100.jpg"], names);
    }

    [Fact]
    public void PathsAreOrderedByTheirNames()
    {
        string a = Path.Combine("folder", "x10.jpg"), b = Path.Combine("folder", "x9.jpg");
        Assert.True(PhotoOrder.ComparePaths(b, a) < 0);
        Assert.Equal(0, PhotoOrder.ComparePaths(a, a));
    }
}
