using Microsoft.Data.Sqlite;
using Microsoft.EntityFrameworkCore;

namespace {{pascal}}.Tests;

public class ShopTests
{
    [Fact]
    public async Task Keeps_a_product()
    {
        await using var connection = new SqliteConnection("Data Source=:memory:");
        await connection.OpenAsync();
        var options = new DbContextOptionsBuilder<Shop>().UseSqlite(connection).Options;
        await using (var shop = new Shop(options))
        {
            await shop.Database.EnsureCreatedAsync();
            shop.Products.Add(new Product { Name = "Tea", Price = 3.5m });
            await shop.SaveChangesAsync();
        }

        await using var again = new Shop(options);
        Assert.Equal("Tea", (await again.Products.SingleAsync()).Name);
    }
}
