const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { test } = require("node:test");

test("the page allows no scripts from other places", () => {
  const page = readFileSync(path.join(__dirname, "..", "index.html"), "utf8");
  assert.match(page, /default-src 'self'/);
});
