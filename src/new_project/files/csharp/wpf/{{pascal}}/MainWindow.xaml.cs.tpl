using System.Windows;

namespace {{pascal}};

public partial class MainWindow : Window
{
    private readonly Clicks clicks = new();

    public MainWindow()
    {
        InitializeComponent();
        DataContext = clicks;
    }

    private void Add(object sender, RoutedEventArgs e) => clicks.Add();
}
