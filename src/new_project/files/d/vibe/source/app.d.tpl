import greetings : greeting;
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
    router.get("/greetings/:name", &greet);
    return router;
}

void greet(scope HTTPServerRequest request, scope HTTPServerResponse response)
{
    response.writeJsonBody(["text": greeting(request.params["name"])]);
}
