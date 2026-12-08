namespace Hex.Core.Photos;

/// <summary>
/// The pictures kept decoded (or as textures), the least lately used let go of first once they weigh more than the
/// budget. What's just put in is never the one let go of, however big, so the picture shown always stays. What's let go
/// of is handed to <see cref="Evicted"/>, which for a texture queues it to be freed on the thread that draws. One thread
/// only, the simulation thread's.
/// </summary>
internal sealed class PhotoCache<TKey, TValue> where TKey : notnull
{
    private readonly Dictionary<TKey, LinkedListNode<Entry>> entries;
    private readonly LinkedList<Entry> order = new();
    private readonly Func<TValue, long> weigh;

    private readonly record struct Entry(TKey Key, TValue Value, long Weight);

    /// <param name="budget">How much it may hold, in whatever <paramref name="weigh"/> counts (bytes).</param>
    /// <param name="weigh">What a value weighs.</param>
    /// <param name="keys">How keys compare, paths without case on Windows.</param>
    public PhotoCache(long budget, Func<TValue, long> weigh, IEqualityComparer<TKey>? keys = null)
    {
        Budget = budget;
        this.weigh = weigh;
        entries = new Dictionary<TKey, LinkedListNode<Entry>>(keys);
    }

    /// <summary>How much it may hold before it lets go of the least lately used.</summary>
    public long Budget { get; set; }

    /// <summary>How much it holds now.</summary>
    public long Weight { get; private set; }

    /// <summary>How many it holds.</summary>
    public int Count => entries.Count;

    /// <summary>Told of every value let go of, by eviction, <see cref="Remove"/>, <see cref="Keep"/> or <see cref="Clear"/>.</summary>
    public Action<TKey, TValue>? Evicted { get; set; }

    /// <summary>The value kept for a key, made the most lately used.</summary>
    public bool TryGet(TKey key, out TValue value)
    {
        if (entries.TryGetValue(key, out LinkedListNode<Entry>? node))
        {
            order.Remove(node);
            order.AddFirst(node);
            value = node.Value.Value;
            return true;
        }
        value = default!;
        return false;
    }

    /// <summary>Whether a key is kept, without making it the most lately used.</summary>
    public bool Contains(TKey key) => entries.ContainsKey(key);

    /// <summary>The value kept for a key without changing its recency in LRU order.</summary>
    public bool TryPeek(TKey key, out TValue value)
    {
        if (entries.TryGetValue(key, out LinkedListNode<Entry>? node))
        {
            value = node.Value.Value;
            return true;
        }
        value = default!;
        return false;
    }

    /// <summary>
    /// Keeps a value, in place of what the key had (which is let go of unless it's the same value), the most lately used
    /// now, and lets go of the least lately used others until it is within its budget again.
    /// </summary>
    public void Put(TKey key, TValue value)
    {
        if (entries.TryGetValue(key, out LinkedListNode<Entry>? old))
        {
            order.Remove(old);
            entries.Remove(key);
            Weight -= old.Value.Weight;
            if (!EqualityComparer<TValue>.Default.Equals(old.Value.Value, value))
                Evicted?.Invoke(key, old.Value.Value);
        }

        long weight = Math.Max(0, weigh(value));
        var node = order.AddFirst(new Entry(key, value, weight));
        entries[key] = node;
        Weight += weight;
        Trim();
    }

    /// <summary>Lets go of a key's value, false when there was none.</summary>
    public bool Remove(TKey key)
    {
        if (!entries.Remove(key, out LinkedListNode<Entry>? node))
            return false;
        order.Remove(node);
        Weight -= node.Value.Weight;
        Evicted?.Invoke(key, node.Value.Value);
        return true;
    }

    /// <summary>Lets go of every value whose key isn't wanted any more (the pictures far from the one shown).</summary>
    public void Keep(Func<TKey, bool> wanted)
    {
        for (LinkedListNode<Entry>? node = order.Last; node is not null;)
        {
            LinkedListNode<Entry>? before = node.Previous;
            if (!wanted(node.Value.Key))
                Remove(node.Value.Key);
            node = before;
        }
    }

    /// <summary>Lets go of everything, the window hidden.</summary>
    public void Clear()
    {
        Entry[] all = [.. order];
        entries.Clear();
        order.Clear();
        Weight = 0;
        foreach (Entry entry in all)
            Evicted?.Invoke(entry.Key, entry.Value);
    }

    /// <summary>The keys from the most lately used to the least, for tests and diagnostics.</summary>
    public IEnumerable<TKey> Keys
    {
        get
        {
            for (LinkedListNode<Entry>? node = order.First; node is not null; node = node.Next)
                yield return node.Value.Key;
        }
    }

    private void Trim()
    {
        while (Weight > Budget && order.Count > 1 && order.Last is { } last)
            Remove(last.Value.Key);
    }
}
