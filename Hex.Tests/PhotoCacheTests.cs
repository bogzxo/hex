using Hex.Core.Photos;

namespace Hex.Tests;

/// <summary>The decoded pictures Hex Photos keeps: the least lately used go first once they weigh more than the budget.</summary>
public sealed class PhotoCacheTests
{
    private static PhotoCache<string, int> Made(long budget, List<string> evicted) =>
        new(budget, weight => weight) { Evicted = (key, _) => evicted.Add(key) };

    [Fact]
    public void TheLeastLatelyUsedGoFirstOverTheBudget()
    {
        List<string> evicted = [];
        PhotoCache<string, int> cache = Made(25, evicted);
        cache.Put("a", 10);
        cache.Put("b", 10);
        Assert.True(cache.TryGet("a", out int a));
        Assert.Equal(10, a);
        cache.Put("c", 10);

        Assert.Equal(["b"], evicted);
        Assert.Equal(["c", "a"], cache.Keys);
        Assert.Equal(20, cache.Weight);
        Assert.False(cache.TryGet("b", out _));
    }

    [Fact]
    public void WhatIsJustPutIsKeptHoweverBig()
    {
        List<string> evicted = [];
        PhotoCache<string, int> cache = Made(10, evicted);
        cache.Put("small", 5);
        cache.Put("huge", 100);
        Assert.Equal(["small"], evicted);
        Assert.True(cache.Contains("huge"));
        Assert.Equal(100, cache.Weight);
    }

    [Fact]
    public void AValueReplacedIsLetGoOf()
    {
        List<string> evicted = [];
        PhotoCache<string, int> cache = Made(100, evicted);
        cache.Put("a", 10);
        cache.Put("a", 20);
        Assert.Equal(["a"], evicted);
        Assert.Equal(20, cache.Weight);
        Assert.Equal(1, cache.Count);

        // The same value again is no eviction
        cache.Put("a", 20);
        Assert.Single(evicted);
    }

    [Fact]
    public void KeepClearAndRemoveLetGoOfWhatTheySay()
    {
        List<string> evicted = [];
        PhotoCache<string, int> cache = Made(100, evicted);
        foreach (string key in (string[])["a", "b", "c", "d"])
            cache.Put(key, 1);

        cache.Keep(key => key is "b" or "d");
        Assert.Equal(["a", "c"], evicted.Order());
        Assert.Equal(2, cache.Count);

        Assert.True(cache.Remove("b"));
        Assert.False(cache.Remove("b"));
        cache.Clear();
        Assert.Equal(0, cache.Count);
        Assert.Equal(0, cache.Weight);
        Assert.Equal(["a", "b", "c", "d"], evicted.Order());
    }

    [Fact]
    public void KeysCompareTheWayTheyAreTold()
    {
        var cache = new PhotoCache<string, int>(100, weight => weight, StringComparer.OrdinalIgnoreCase);
        cache.Put(@"C:\A.JPG", 1);
        Assert.True(cache.TryGet(@"c:\a.jpg", out _));
    }
}
