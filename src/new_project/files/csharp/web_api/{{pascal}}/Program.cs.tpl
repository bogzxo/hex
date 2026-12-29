using {{pascal}};

var app = WebApplication.CreateBuilder(args).Build();

app.MapGet("/", () => Greeting.For("world"));
app.MapGet("/greetings/{name}", (string name) => new { Text = Greeting.For(name) });

app.Run();
