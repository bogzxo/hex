"use client";

import { useState } from "react";

export function Counter() {
  const [count, setCount] = useState(0);
  const add = () => {
    setCount(count + 1);
  };
  return <button onClick={add}>Clicks: {count}</button>;
}
