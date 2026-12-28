namespace {{pascal}};

public class FirstTests
{
    [Fact]
    public void Numbers_add_up() => Assert.Equal(5, 2 + 3);

    [Theory]
    [InlineData("Ada", 3)]
    [InlineData("", 0)]
    public void A_text_has_a_length(string text, int length) => Assert.Equal(length, text.Length);
}
