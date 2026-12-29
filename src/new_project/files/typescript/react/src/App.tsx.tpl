import { useState } from "react";

export function App() {
  const [count, setCount] = useState(0);
  const add = () => {
    setCount(count + 1);
  };
  return (
    <main>
      <h1>{{html}}</h1>
      <button onClick={add}>Clicks: {count}</button>
    </main>
  );
}
