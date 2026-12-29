import { render, screen } from "@testing-library/react";
import { expect, test, vi } from "vitest";

import { App } from "./App.tsx";

test("shows the greeting of the server", async () => {
  vi.stubGlobal("fetch", async (path: string) => Response.json({ text: `Asked ${path}` }));
  render(<App />);
  expect((await screen.findByText(/Asked/)).textContent).toBe("Asked /api/greetings/world");
});
