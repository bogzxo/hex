import vibe.vibe;

void main()
{
    auto settings = new HTTPServerSettings("127.0.0.1:8080");
    auto listener = listenHTTP(settings, routes());
    scope (exit)
        listener.stopListening();
    runApplication();
}

URLRouter routes()
{
    auto router = new URLRouter;
    router.get("/", (scope request, scope response) { response.writeBody("Hello, world!"); });
    router.get("/greetings/:name", &greeting);
    return router;
}

void greeting(scope HTTPServerRequest request, scope HTTPServerResponse response)
{
    response.writeJsonBody(["text": textFor(request.params["name"])]);
}

string textFor(string name)
{
    return "Hello, " ~ name ~ "!";
}

unittest
{
    assert(textFor("Ada") == "Hello, Ada!");
}
