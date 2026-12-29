import { TestBed } from "@angular/core/testing";

import { App } from "./app";

test("counts clicks", async () => {
  const fixture = TestBed.createComponent(App);
  await fixture.whenStable();
  const button: HTMLButtonElement = fixture.nativeElement.querySelector("button");
  button.click();
  await fixture.whenStable();
  expect(button.textContent).toBe("Clicks: 1");
});
