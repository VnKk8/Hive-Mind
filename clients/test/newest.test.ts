import assert from "node:assert/strict"
import fs from "node:fs"
import { createServer } from "node:http"
import type { AddressInfo } from "node:net"
import os from "node:os"
import path from "node:path"
import { after, beforeEach, test } from "node:test"
import pkg from "../package.json" with { type: "json" }
import { kept, PROGRAM, start } from "../core/newest.ts"

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "hive-newest-"))
const cache = (process.env.XDG_CACHE_HOME = path.join(dir, "cache"))
const program = (version: string, code = `export const run = (...given) => ["${version}", ...given].join(" ")\n`) => `// Hive ${version} for a test, updates itself.\n${code}`

let answer: { status?: number; text: string; headers?: Record<string, string> } | undefined, asked: object[] = [], connections = 0
const server = createServer((request, response) => {
  asked.push({ url: request.url, agent: request.headers["user-agent"], authorization: request.headers.authorization })
  if (answer) response.writeHead(answer.status ?? 200, answer.headers).end(answer.text)
  // Without an answer the server is there and says nothing.
}).on("connection", () => connections++)
await new Promise<void>((done) => server.listen(0, "127.0.0.1", done))
const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`
after(() => (server.closeAllConnections(), server.close(), fs.rmSync(dir, { recursive: true, force: true })))

let n = 0, logs: string[] = []
beforeEach(() => {
  n++
  asked = []
  logs = []
  connections = 0
})
/** What runs at a start: "installed", or the version of the program that came from the server. */
const look = (more: object = {}) => start({ url, name: `test-${n}.mjs`, log: (t: string) => logs.push(t), seconds: 0.5, ...more }, (...given: string[]) => ["installed", ...given].join(" "))

test("runs the program that the server has, and asks without the token", async () => {
  answer = { text: program("2.0.0") }
  assert.equal(await start({ url, name: `test-${n}.mjs`, log: () => {} }, () => "installed", "here"), "2.0.0 here", "it gets what the installed one would get")
  assert.deepEqual(asked, [{ url: `/clients/test-${n}.mjs`, agent: `hive/${pkg.version}`, authorization: undefined }])
})

test("follows the server to every version, also back, and while the same agent is running", async () => {
  for (const version of ["2.0.0", "3.0.0", "0.9.0", "3.0.0"]) {
    answer = { text: program(version) }
    assert.equal(await look(), version)
  }
})

for (const [what, away] of Object.entries({ "is silent": undefined, "has an error": { status: 500, text: "// Hive broken" }, "is replaced by a sign-in page": { text: "<html>Sign in</html>" }, "sends somewhere else": { status: 302, text: "", headers: { location: "https://example.com/x.mjs" } } }))
  test(`takes the last program when the server ${what}, and the installed one if there is none`, async () => {
    answer = away
    assert.equal(await look(), "installed")
    answer = { text: program("2.0.0") }
    await look()
    answer = away
    assert.equal(await look(), "2.0.0")
  })

for (const [what, code] of Object.entries({ "cannot be read": "this is no program", "was cut on the way": "const run = () => 6", "fails at once": `export const run = () => { throw new Error("needs a newer Node.js") }`, "fails a little later": `export const run = async () => { throw new Error("needs a newer Node.js") }` }))
  test(`a new program that ${what} does not push out the last good one`, async () => {
    const broken = { text: program("6.0.0", code) }
    answer = broken
    assert.equal(await look(), "installed", "nothing good yet")
    assert.match(logs.join(), /does not start/)
    answer = { text: program("5.0.0") }
    assert.equal(await look(), "5.0.0")
    answer = broken
    assert.equal(await look(), "5.0.0")
    answer = undefined
    assert.equal(await look(), "5.0.0", "also when the server is away afterwards")
    answer = { text: program("7.0.0") }
    assert.equal(await look(), "7.0.0", "and the repaired one runs at once")
  })

test("an error of the installed program itself is not hidden", async () => {
  answer = undefined
  await assert.rejects(async () => start({ url, name: `test-${n}.mjs`, log: () => {}, seconds: 0.1 }, () => { throw new Error("own") }), /own/)
})

test("says it when it cannot keep a program, and runs the installed one", async () => {
  answer = { text: program("2.0.0") }
  process.env.XDG_CACHE_HOME = path.join(dir, "a-file")
  fs.writeFileSync(process.env.XDG_CACHE_HOME, "")
  try {
    assert.equal(await look(), "installed")
    assert.match(logs.join(), /does not update itself/)
  } finally {
    process.env.XDG_CACHE_HOME = cache
  }
})

test("a damaged copy is no problem", async () => {
  answer = { text: program("2.0.0") }
  await look()
  const folder = kept(url, `test-${n}.mjs`)
  for (const file of fs.readdirSync(folder)) if (file.endsWith(".mjs")) fs.writeFileSync(path.join(folder, file), "damaged")
  assert.equal(await look(), "2.0.0", "the server has it again")
  answer = undefined
  fs.writeFileSync(path.join(folder, "last"), "nowhere.mjs")
  assert.equal(await look(), "installed")
})

test("many starts at once all get the new program", async () => {
  answer = { text: program("2.0.0") }
  assert.deepEqual(new Set(await Promise.all(Array.from({ length: 20 }, () => look()))), new Set(["2.0.0"]))
  assert.deepEqual(logs, [])
})

test("does not even load the program of a server from before this, because that one starts by itself", async () => {
  answer = { text: `// Hive 0.1.0 for a test. MIT License.\nglobalThis.startedByItself = true\n` }
  assert.equal(await look(), "installed")
  assert.equal("startedByItself" in globalThis, false)
  assert.deepEqual(logs, [])
})

test("the built files are ones that an installed file accepts", () => {
  for (const name of ["opencode.js", "hive.mjs"]) assert.match(fs.readFileSync(path.join(import.meta.dirname, "../dist", name), "utf8"), PROGRAM)
})

test("loads nothing without protection on the way, without an address, or when the person does not want it", async () => {
  answer = { text: program("2.0.0") }
  assert.equal(await look({ url: url.replace("127.0.0.1", "hive.example.com") }), "installed")
  assert.equal(await look({ url: undefined }), "installed")
  assert.equal(await look({ update: false }), "installed")
  assert.deepEqual(asked, [])
})

test("asks nobody for a program when the check of certificates is turned off, but the last one still runs", async () => {
  const secure = url.replace("http:", "https:"), folder = kept(secure, `test-${n}.mjs`)
  fs.mkdirSync(folder, { recursive: true })
  fs.writeFileSync(path.join(folder, "good.mjs"), program("2.0.0"))
  fs.writeFileSync(path.join(folder, "last"), "good.mjs")
  process.env.NODE_TLS_REJECT_UNAUTHORIZED = "0"
  try {
    assert.equal(await look({ url: secure }), "2.0.0")
    assert.equal(connections, 0)
    assert.match(logs.join(), /NODE_TLS_REJECT_UNAUTHORIZED/)
  } finally {
    delete process.env.NODE_TLS_REJECT_UNAUTHORIZED
  }
})

test("two servers do not share a program", () => assert.notEqual(kept("https://a.example.com", "x.mjs"), kept("https://b.example.com", "x.mjs")))
