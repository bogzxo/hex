namespace {{pascal}}.Tests;

public class ClicksTests
{
    [Fact]
    public void Counts_clicks()
    {
        var clicks = new Clicks();
        clicks.Add();
        Assert.Equal("Clicks: 1", clicks.Text);
    }
}
