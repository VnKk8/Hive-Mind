import assert from "node:assert/strict"
import { test } from "node:test"
import { redact, redactAll } from "../core/redact.ts"
import shared from "../../shared/redact.json" with { type: "json" }

test("the same cases as on the server", () => {
  for (const [input, expected] of shared.cases) assert.equal(redact(input), expected)
})

test("inside a tool call too", () => {
  assert.deepEqual(redactAll({ working_on: "mail kim@example.com", learned: ["token=abc123def", 5, null] }), { working_on: "mail (email removed)", learned: ["token=(removed)", 5, null] })
})
