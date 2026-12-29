<Window x:Class="{{pascal}}.MainWindow"
        xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        Title="{{html}}" Width="640" Height="400" WindowStartupLocation="CenterScreen">
    <StackPanel HorizontalAlignment="Center" VerticalAlignment="Center">
        <TextBlock Text="{{html}}" FontSize="24" Margin="0,0,0,16" />
        <Button Content="{Binding Text}" Click="Add" Padding="16,8" />
    </StackPanel>
</Window>
