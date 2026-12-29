import { fireEvent, render, screen } from "@testing-library/vue";
import { expect, test } from "vitest";

import App from "./App.vue";

test("counts clicks", async () => {
  render(App);
  const button = screen.getByRole("button");
  await fireEvent.click(button);
  expect(button.textContent).toBe("Clicks: 1");
});
