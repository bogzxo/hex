import { fireEvent, render, screen } from "@testing-library/react";
import { expect, test } from "vitest";

import { App } from "./App.tsx";

test("counts clicks", () => {
  render(<App />);
  const button = screen.getByRole("button");
  fireEvent.click(button);
  expect(button.textContent).toBe("Clicks: 1");
});
