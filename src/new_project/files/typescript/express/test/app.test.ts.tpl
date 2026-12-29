import assert from "node:assert/strict";
import type { AddressInfo } from "node:net";
import { test } from "node:test";

import { app } from "../src/app.ts";

test("greets by name", async () => {
  const server = app.listen(0);
  try {
    const { port } = server.address() as AddressInfo;
    const response = await fetch(`http://localhost:${port}/greetings/Ada`);
    assert.deepEqual(await response.json(), { text: "Hello, Ada!" });
  } finally {
    server.close();
  }
});
