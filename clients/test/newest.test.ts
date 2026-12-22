import assert from "node:assert/strict"
import fs from "node:fs"
import { createServer } from "node:http"
import type { AddressInfo } from "node:net"
import os from "node:os"
import path from "node:path"
import { after, beforeEach, test } from "node:test"
import { cached, newest, PROGRAM } from "../core/newest.ts"

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "hive-newest-"))
process.env.XDG_CACHE_HOME = path.join(dir, "cache")
const program = (version: string, code = `export const run = () => "${version}"\n`) => `// Hive ${version} for a test, updates itself.\n${code}`

let answer: { status?: number; text: string; headers?: Record<string, string> } | undefined, asked: { url?: string; authorization?: string }[] = []
const server = createServer((request, response) => {
  asked.push({ url: request.url, authorization: request.headers.authorization })
  if (answer) response.writeHead(answer.status ?? 200, answer.headers).end(answer.text)
  // Without an answer the server is there and says nothing.
})
await new Promise<void>((done) => server.listen(0, "127.0.0.1", done))
const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`
after(() => (server.closeAllConnections(), server.close(), fs.rmSync(dir, { recursive: true, force: true })))

let n = 0, own = "", logs: string[] = []
beforeEach(() => {
  own = path.join(dir, `own-${n++}.mjs`)
  fs.writeFileSync(own, program("1.0.0"))
  asked = []
  logs = []
})
/** Every test has a program name of its own: a module that was loaded once stays in memory. */
const look = async (more: object = {}, name = `test-${n}.mjs`) => (await newest({ url, name, own, log: (t) => logs.push(t), seconds: 0.5, ...more }))?.run?.()

test("runs the program that the server has, and asks without the token", async () => {
  answer = { text: program("2.0.0") }
  assert.equal(await look(), "2.0.0")
  assert.deepEqual(asked, [{ url: `/clients/test-${n}.mjs`, authorization: undefined }])
  assert.equal(fs.readFileSync(own, "utf8"), program("1.0.0"), "the file of the person, perhaps in a repository, stays as it is")
})

test("follows the server back to an older version", async () => {
  answer = { text: program("0.9.0") }
  assert.equal(await look(), "0.9.0")
})

test("needs nothing when the file on the PC is the one of the server, also with Windows line ends", async () => {
  fs.writeFileSync(own, program("1.0.0").replaceAll("\n", "\r\n"))
  fs.mkdirSync(path.dirname(cached(url, `test-${n}.mjs`)), { recursive: true })
  fs.writeFileSync(cached(url, `test-${n}.mjs`), program("0.5.0"))
  answer = { text: program("1.0.0") }
  assert.equal(await look(), undefined)
  answer = { status: 503, text: "" }
  assert.equal(await look(), undefined, "an old copy must not come back when the server is away")
})

for (const [what, away] of Object.entries({ "is silent": undefined, "has an error": { status: 500, text: "// Hive broken" }, "is replaced by a sign-in page": { text: "<html>Sign in</html>" }, "sends somewhere else": { status: 302, text: "", headers: { location: "https://example.com/x.mjs" } } }))
  test(`takes the last program when the server ${what}, and its own if there is none`, async () => {
    answer = away
    assert.equal(await look(), undefined)
    fs.mkdirSync(path.dirname(cached(url, `test-${n}.mjs`)), { recursive: true })
    fs.writeFileSync(cached(url, `test-${n}.mjs`), program("2.0.0"))
    assert.equal(await look(), "2.0.0")
  })

test("a program that does not start is not used and not kept", async () => {
  answer = { text: program("2.0.0", "this is no program") }
  assert.equal(await look(), undefined)
  assert.match(logs.join(), /does not start/)
  assert.equal(fs.existsSync(cached(url, `test-${n}.mjs`)), false)
})

test("does not even load the program of a server from before this, because that one starts by itself", async () => {
  answer = { text: `// Hive 0.1.0 for a test. MIT License.\nglobalThis.startedByItself = true\n` }
  assert.equal(await look(), undefined)
  assert.equal("startedByItself" in globalThis, false)
  assert.deepEqual(logs, [])
})

test("the built files are ones that an installed file accepts", () => {
  for (const name of ["opencode.js", "hive.mjs"]) assert.match(fs.readFileSync(path.join(import.meta.dirname, "../dist", name), "utf8"), PROGRAM)
})

test("loads nothing without protection on the way, without an address, or when the person does not want it", async () => {
  answer = { text: program("2.0.0") }
  assert.equal(await look({ url: url.replace("127.0.0.1", "hive.example.com") }), undefined)
  assert.equal(await look({ url: undefined }), undefined)
  assert.equal(await look({ update: false }), undefined)
  assert.deepEqual(asked, [])
})

test("two servers do not share a program", () => assert.notEqual(cached("https://a.example.com", "x.mjs"), cached("https://b.example.com", "x.mjs")))
