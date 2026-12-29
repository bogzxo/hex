using System.ComponentModel;

namespace {{pascal}};

public sealed class Clicks : INotifyPropertyChanged
{
    private int count;

    public event PropertyChangedEventHandler? PropertyChanged;

    public string Text => $"Clicks: {count}";

    public void Add()
    {
        count++;
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(Text)));
    }
}
