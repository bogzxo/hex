using {{pascal}};
using Microsoft.EntityFrameworkCore;

var builder = WebApplication.CreateBuilder(args);
builder.Services.AddDbContext<Shop>(options => options.UseSqlite("Data Source={{ident}}.db"));

var app = builder.Build();
using (var scope = app.Services.CreateScope())
{
    // Replace it with migrations before the tables change for the first time.
    scope.ServiceProvider.GetRequiredService<Shop>().Database.EnsureCreated();
}

app.MapGet("/", () => Results.Redirect("/products"));
app.MapGet("/products", (Shop shop) => shop.Products.OrderBy(product => product.Name).ToListAsync());
app.MapPost("/products", async (Product product, Shop shop) =>
{
    shop.Products.Add(product);
    await shop.SaveChangesAsync();
    return Results.Created($"/products/{product.Id}", product);
});

app.Run();
