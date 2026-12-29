import { useEffect, useState } from "react";

export function App() {
  const [name, setName] = useState("world");
  const [text, setText] = useState("");

  useEffect(() => {
    const request = new AbortController();
    fetch(`/api/greetings/${encodeURIComponent(name || "world")}`, { signal: request.signal })
      .then((response) => response.json())
      .then((greeting: { text: string }) => setText(greeting.text))
      .catch((error: unknown) => {
        if (!request.signal.aborted) setText(String(error));
      });
    return () => request.abort();
  }, [name]);

  return (
    <main>
      <h1>{text}</h1>
      <input aria-label="Name" value={name} onChange={(event) => setName(event.target.value)} />
    </main>
  );
}
