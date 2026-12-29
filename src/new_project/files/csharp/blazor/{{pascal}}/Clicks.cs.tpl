namespace {{pascal}};

public sealed class Clicks
{
    public int Count { get; private set; }

    public string Text => $"Clicks: {Count}";

    public void Add() => Count++;
}
