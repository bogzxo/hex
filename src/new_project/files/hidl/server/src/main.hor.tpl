namespace {{pascal}};

struct Line { who: text, words: text }

var clients: list<WebSocket> = [];

func greeting(name: text): text => $"Hello, {name}!";

func serve(address: text): HttpServer => http.serve(address, new {
    "GET /": request => http.file_response("pages/chat.html"),
    "GET /greetings/:name": request => http.json_response(200, new { text: greeting(request.params.name) }),
    "WS /chat": socket => chat(socket),
});

func main() {
    let server = serve("127.0.0.1:8080");
    println($"Listening on {server.url}");
}

// Sends each line to everyone who is connected. The connection closes when this returns.
func chat(socket: WebSocket) {
    clients.push(socket);
    while true {
        let message = await socket.receive();
        if message == null { break; }
        // What comes over the network may be anything.
        let line: Line? = try message.json() else null;
        if line == null { continue; }
        for client in clients { client.send(line); }
    }
    clients = clients.filter(client => client != socket);
}
