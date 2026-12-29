<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>{{html}}</title>
    <style>
      :root { color-scheme: light dark; font-family: system-ui, sans-serif; }
      body { max-width: 40rem; margin: 4rem auto; padding: 0 1rem; }
    </style>
  </head>
  <body>
    <h1>{{html}}</h1>
    <ul id="lines" aria-live="polite"></ul>
    <form>
      <label>Name <input name="who" value="Ada" required /></label>
      <label>Message <input name="words" autocomplete="off" required /></label>
      <button>Send</button>
    </form>
    <script>
      const socket = new WebSocket(`ws://${location.host}/chat`);
      const lines = document.getElementById("lines");
      const form = document.querySelector("form");

      socket.addEventListener("message", (event) => {
        const { who, words } = JSON.parse(event.data);
        const line = document.createElement("li");
        line.textContent = `${who}: ${words}`;
        lines.append(line);
      });

      form.addEventListener("submit", (event) => {
        event.preventDefault();
        socket.send(JSON.stringify(Object.fromEntries(new FormData(form))));
        form.elements.words.value = "";
      });
    </script>
  </body>
</html>
