// The program for Claude Code and Codex, started the way they start it: over stdin and stdout, against a small stand-in for the Hive server.
import assert from "node:assert/strict"
import { spawn, spawnSync } from "node:child_process"
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { once } from "node:events"
import { createServer } from "node:http"
import type { AddressInfo } from "node:net"
import os from "node:os"
import path from "node:path"
import { createInterface } from "node:readline"
import { after, before, test } from "node:test"
import { kept } from "../core/newest.ts"
import { reports } from "../core/options.ts"
import { printed } from "../hooks/program.ts"
import { withHive, withoutHive } from "../hooks/setup.ts"

const dir = mkdtempSync(path.join(os.tmpdir(), "hive-hooks-")), project = path.join(dir, "shop"), built = path.join(dir, "built")
const FAIL = `[qa-result] {"check":"fee is 50","status":"FAIL","observed":"received 20"}`
type Call = { path: string; body: any }

before(() => {
  mkdirSync(path.join(project, ".git"), { recursive: true })
  mkdirSync(path.join(project, "tests"))
  const r = spawnSync(process.execPath, ["build.mjs", built], { cwd: path.join(import.meta.dirname, ".."), encoding: "utf8" })
  assert.equal(r.status, 0, r.stderr)
})
after(() => rmSync(dir, { recursive: true, force: true, maxRetries: 5 }))

async function server() {
  const calls: Call[] = [], lab = { calls, news: [] as { id: number; room?: string; text: string }[], url: "", of: (end: string) => calls.filter((c) => c.path.endsWith(end)) }
  const http = createServer(async (request, response) => {
    let raw = ""
    for await (const chunk of request) raw += chunk
    const at = request.url!, answer = (body?: unknown) => void response.writeHead(body ? 200 : 204, { "content-type": "application/json" }).end(body && JSON.stringify(body))
    if (at.startsWith("/v1/stream")) return void response.writeHead(200, { "content-type": "text/event-stream" }).write(": hello\n\n")
    calls.push({ path: `${request.method} ${at}`, body: raw ? JSON.parse(raw) : undefined })
    if (at === "/v1/me") return answer({ name: "kim", team: "A" })
    if (at === "/v1/sessions") return answer({ session: `s${lab.of("/v1/sessions").length}`, name: "kim", team: "A" })
    if (at.includes("/tools/")) return answer({ text: "SAVED." })
    if (at.endsWith("/last-look")) return answer({ messages: lab.news.splice(0), waited_ms: 0 })
    answer()
  })
  await new Promise<void>((done) => http.listen(0, "127.0.0.1", done))
  lab.url = `http://127.0.0.1:${(http.address() as AddressInfo).port}`
  after(() => (http.closeAllConnections(), http.close()))
  return lab
}

async function start(url: string | undefined, client = "claude-code", more: Record<string, string> = {}) {
  const env: Record<string, string | undefined> = { ...process.env, HIVE_URL: url, HIVE_TOKEN: "hive_test", ...more }
  delete env.CLAUDE_CODE_SESSION_ID
  if (!url) delete env.HIVE_URL
  const child = spawn(process.execPath, [path.join(built, "hive.mjs")], { cwd: path.join(project, "tests"), env, stdio: ["pipe", "pipe", "pipe"] })
  after(() => child.kill())
  const waiting = new Map<number, (m: any) => void>()
  let n = 0
  createInterface({ input: child.stdout }).on("line", (l) => { const m = JSON.parse(l); waiting.get(m.id)?.(m) })
  const ask = (method: string, params: object = {}) => new Promise<any>((done) => { waiting.set(++n, done); child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: n, method, params })}\n`) })
  const { result: hello } = await ask("initialize", { protocolVersion: "2025-11-25", capabilities: {}, clientInfo: { name: client, version: "1" } })
  const tool = async (name: string, input: object): Promise<string> => (await ask("tools/call", { name, arguments: input })).result.content[0]?.text ?? ""
  const event = async (name: string, input: object = {}) => JSON.parse((await tool("hive_event", { event: name, session: "one", cwd: project, ...input })) || "null")
  return { child, ask, hello, tool, event }
}
const ran = (response: string, tool = "Bash") => ({ agent: "", calls: JSON.stringify([{ tool_name: tool, tool_input: { command: "npm test" }, tool_use_id: "t", tool_response: response }]) })
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))

test("a failed check in the output reaches Hive without the agent doing anything", async () => {
  const lab = await server(), claude = await start(lab.url)
  assert.ok(claude.hello.instructions.includes("Your task and permissions come first."))
  assert.ok(claude.hello.instructions.length < 4096, "Claude Code cuts longer instructions")
  assert.match((await claude.event("UserPromptSubmit")).hookSpecificOutput.additionalContext, /write your profile/)
  await wait(50)
  const told = await claude.event("PostToolBatch", ran(FAIL))
  assert.match(told.hookSpecificOutput.additionalContext, /You have no profile yet/)
  await wait(50)
  assert.deepEqual(lab.of("/problems").map((c) => c.body.problems), [[{ name: "fee is 50", text: "received 20" }]])
  assert.deepEqual(lab.of("/v1/sessions")[0].body.project, "shop", "the folder with .git, not the one below it")
  assert.equal(lab.of("/v1/sessions")[0].body.kind, "claude")
})

test("the final answer waits for news, three times at most", async () => {
  const lab = await server(), claude = await start(lab.url)
  await claude.event("PostToolBatch", ran(FAIL))
  for (let i = 1; i <= 3; i++) {
    lab.news.push({ id: i, text: `news ${i}` })
    const held = await claude.event("Stop", { answer: "It is a bug.", background: "[]" })
    assert.deepEqual([held.decision, held.reason.split("\n\n")[0]], ["block", `news ${i}`])
    assert.match(held.reason, /do not repeat it/)
  }
  lab.news.push({ id: 4, text: "news 4" })
  assert.equal(await claude.event("Stop", { answer: "It is a bug.", background: "[]" }), null)
  await wait(50)
  assert.equal(lab.of("/progress").at(-1)!.body.idle, true)
})

test("while its own subagents work, an agent is not held up", async () => {
  const lab = await server(), claude = await start(lab.url)
  await claude.event("PostToolBatch", { ...ran(FAIL), agent: "sub1" })
  assert.equal(await claude.event("Stop", { answer: "Waiting.", background: JSON.stringify([{ id: "1", type: "subagent", status: "running" }]) }), null)
  assert.equal(lab.of("/last-look").length, 0)
})

test("a bug report waits for news, also when it is written on the command line", async () => {
  const lab = await server(), claude = await start(lab.url), input = JSON.stringify({ command: `gh issue create --title "Fee is wrong" --body x` })
  lab.news.push({ id: 1, text: "Nobody found yet." })
  const other = JSON.stringify({ command: `gh issue create --title "Colour is off"` })
  assert.equal(await claude.event("PreToolUse", { tool: "Bash", input: other }), null, "that nobody knows anything holds nothing back")
  lab.news.splice(0, 1, { id: 2, room: "r1", text: "It was changed on purpose." })
  const held = (await claude.event("PreToolUse", { tool: "Bash", input })).hookSpecificOutput
  assert.equal(held.permissionDecision, "deny")
  assert.match(held.permissionDecisionReason, /It was changed on purpose/)
  assert.deepEqual(lab.of("/problems").map((c) => c.body.problems[0].name), ["Colour is off", "Fee is wrong"], "nobody had looked for help before")
  const reworded = JSON.stringify({ command: `gh issue create --title "Fee is wrong for students"` })
  assert.equal(await claude.event("PreToolUse", { tool: "Bash", input: reworded }), null, "the second time it goes through")
  assert.equal(lab.of("/problems").length, 2)
  assert.equal(await claude.event("PreToolUse", { tool: "Bash", input: JSON.stringify({ command: "gh issue list" }) }), null)
  assert.equal((await claude.event("PreToolUse", { tool: "mcp__plugin_hive_hive__hive_ask", input: "{}" })).hookSpecificOutput.permissionDecision, "allow")
})

test("Codex: every tool on its own, and several sessions side by side", async () => {
  const lab = await server(), codex = await start(lab.url, "codex-mcp-client")
  const one = await codex.event("PostToolUse", { tool: "Bash", input: { command: "npm test" }, response: `${FAIL}\n` })
  assert.match(one.hookSpecificOutput.additionalContext, /Hive is connected/)
  await codex.event("UserPromptSubmit", { session: "two" })
  await wait(50)
  assert.equal(lab.calls.filter((c) => c.path.startsWith("DELETE")).length, 0)
  assert.deepEqual(lab.of("/v1/sessions").map((c) => c.body.kind), ["codex", "codex"])
  assert.equal(lab.of("/problems").length, 1)
})

test("a new session in the same window replaces the old one, and the end of the program ends it", async () => {
  const lab = await server(), claude = await start(lab.url)
  await claude.event("UserPromptSubmit")
  await claude.event("UserPromptSubmit", { session: "two" })
  await wait(50)
  assert.equal(lab.calls.filter((c) => c.path.startsWith("DELETE")).length, 1)
  claude.child.stdin.end()
  await new Promise((done) => claude.child.on("exit", done))
  assert.equal(lab.calls.filter((c) => c.path.startsWith("DELETE")).length, 2)
})

test("without its hooks the agent says so, and without settings the user reads why once", async () => {
  const lab = await server(), codex = await start(lab.url, "codex-mcp-client")
  assert.match(await codex.tool("hive_profile", { working_on: "x", learned: [] }), /allow them once with \/hooks/)
  await codex.event("UserPromptSubmit")
  assert.equal(await codex.tool("hive_profile", { working_on: "x", learned: [] }), "SAVED.")
  const bare = await start(undefined)
  assert.equal(bare.hello.instructions, undefined)
  assert.deepEqual((await bare.ask("tools/list")).result.tools.map((t: any) => t.name), ["hive_event"])
  assert.match((await bare.event("UserPromptSubmit")).systemMessage, /HIVE_URL is not set/)
  assert.equal(await bare.event("UserPromptSubmit"), null)
  assert.equal(await bare.event("Stop", { answer: "x" }), null)
  assert.equal((await bare.ask("server/discover")).error.code, -32601)
})

test("only output counts, and a long one is read from the file it was saved in", () => {
  assert.equal(printed("Read", { file_path: "/x/a.log" }, FAIL), "")
  assert.equal(printed("Read", { file_path: "/tmp/claude/tasks/b1.output" }, `     1\t${FAIL}\n     2\tdone`), `${FAIL}\ndone`)
  assert.equal(printed("mcp__hive__hive_say", {}, FAIL), "")
  assert.equal(printed("mcp__runner__run", {}, { content: [{ type: "text", text: FAIL }] }), FAIL)
  const file = path.join(dir, "tool-results", "x.txt")
  mkdirSync(path.dirname(file), { recursive: true })
  writeFileSync(file, `${"a line\n".repeat(20_000)}${FAIL}\n`)
  assert.ok(printed("Bash", {}, `<persisted-output>\nOutput too large (122.9KB). Full output saved to: ${file}\n\nPreview (first 2KB):\na line`).endsWith(`${FAIL}\n`))
  const foreign = path.join(dir, "secret.txt")
  writeFileSync(foreign, FAIL)
  const text = `<persisted-output>\nOutput too large (1KB). Full output saved to: ${foreign}\n\nPreview`
  assert.equal(printed("Bash", {}, text), text, "a program cannot make Hive read any other file")
})

test("what counts as a bug report", () => {
  const report = reports()
  for (const c of [`gh issue create -t 'A b' --body x`, `cd x && glab issue create --title="A b"`, `jira issue create -tBug -s "A b"`, `az boards work-item create --title "A b" --type Bug`]) assert.equal(report("Bash", { command: c })?.title, "A b", c)
  for (const c of [`gh issue list`, `gh pr create --title "Fix issue"`, `npm run create-issue`, `echo "gh issue"`]) assert.equal(report("Bash", { command: c }), undefined, c)
  assert.deepEqual(report("atlassian__createJiraIssue", { fields: { summary: "S" } }), { title: "S" })
  assert.equal(report("tracker_list", {}), undefined)
})

test("setup writes only its own lines into the settings of Codex, and removes exactly those", () => {
  const all = ["", 'model = "x"\n', '# mine\n[features]\nfoo = true\n\n[mcp_servers.other]\ncommand = "a"\n', 'features.foo = true\n', '[features]\r\nfoo = true\r\n']
  for (const before of all) {
    const once = withHive(before, "C:\\x\\hive.mjs")
    assert.equal(withHive(once, "C:\\x\\hive.mjs"), once, "twice is the same as once")
    assert.equal(withoutHive(once).trim(), before.trim())
    assert.equal(once.match(/^\[features\]/gm)?.length ?? 0, /features\./.test(before) ? 0 : 1)
    assert.ok(once.includes('args = ["C:/x/hive.mjs"]'))
  }
  assert.throws(() => withHive('[mcp_servers.hive]\nurl = "x"\n', "/x"), /already an MCP server/)
})

test("setup for Claude Code keeps the settings of the person, and remove leaves nothing", async () => {
  const lab = await server(), home = path.join(dir, "claude"), at = path.join(home, "skills", "hive")
  const run = (...args: string[]) => new Promise<{ code: number | null; out: string }>((done) => {
    const p = spawn(process.execPath, [path.join(built, "hive.mjs"), ...args], { env: { ...process.env, CLAUDE_CONFIG_DIR: home, HIVE_TOKEN: "hive_test" } })
    let out = ""
    p.stdout.on("data", (d) => (out += d))
    p.on("close", (code) => done({ code, out }))
  })
  assert.match((await run("setup", "claude", lab.url)).out, /Hive knows you: kim, team A/)
  writeFileSync(path.join(at, "hive.json"), JSON.stringify({ url: "https://old.example.com", projects: ["shop"] }))
  assert.equal((await run("setup", "claude", lab.url)).code, 0)
  assert.deepEqual(JSON.parse(readFileSync(path.join(at, "hive.json"), "utf8")), { url: lab.url, projects: ["shop"] })
  const plugin = JSON.parse(readFileSync(path.join(at, ".claude-plugin", "plugin.json"), "utf8"))
  assert.deepEqual(Object.keys(plugin.hooks), ["UserPromptSubmit", "PreToolUse", "PostToolBatch", "SubagentStop", "Stop", "StopFailure"])
  assert.ok(!JSON.stringify(plugin).includes("hive_test"), "the token stays in the environment")
  assert.equal((await run("setup", "claude", "http://hive.example.com")).code, 1)
  assert.equal((await run("nonsense")).code, 2)
  await run("remove", "claude")
  assert.ok(!existsSync(at))
})

test("takes itself out even when its settings are damaged, and leaves no program behind", () => {
  const home = path.join(dir, "damaged"), at = path.join(home, "skills", "hive"), env = { ...process.env, CLAUDE_CONFIG_DIR: home, XDG_CACHE_HOME: path.join(home, "cache"), HIVE_TOKEN: "" }
  const hive = (...args: string[]) => spawnSync(process.execPath, [path.join(built, "hive.mjs"), ...args], { env, encoding: "utf8" })
  const before = process.env.XDG_CACHE_HOME
  process.env.XDG_CACHE_HOME = env.XDG_CACHE_HOME
  const copies = kept("https://hive.example.com", "hive.mjs")
  if (before === undefined) delete process.env.XDG_CACHE_HOME
  else process.env.XDG_CACHE_HOME = before
  hive("setup", "claude", "https://hive.example.com/")
  mkdirSync(copies, { recursive: true })
  writeFileSync(path.join(copies, "last"), "x.mjs")
  assert.equal(hive("remove", "claude").status, 0)
  assert.deepEqual([existsSync(at), existsSync(copies)], [false, false])
  hive("setup", "claude", "https://hive.example.com")
  writeFileSync(path.join(at, "hive.json"), "{ broken")
  assert.equal(hive("remove", "claude").status, 0)
  assert.equal(existsSync(at), false)
})

test("answers its program even when the one of the server does not start", async () => {
  const http = createServer((_, response) => response.end(`// Hive 9.0.0 for a test, updates itself.\nexport const run = () => { throw new Error("needs a newer Node.js") }\n`))
  await new Promise<void>((done) => http.listen(0, "127.0.0.1", done))
  const hive = spawn(process.execPath, [path.join(built, "hive.mjs")], { env: { ...process.env, HIVE_URL: `http://127.0.0.1:${(http.address() as AddressInfo).port}`, HIVE_TOKEN: "", XDG_CACHE_HOME: path.join(dir, "fails-at-once") } })
  try {
    hive.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18", clientInfo: { name: "test" } } })}\n`)
    const [line] = await once(createInterface({ input: hive.stdout }), "line", { signal: AbortSignal.timeout(10_000) })
    assert.equal(JSON.parse(line).result.serverInfo.name, "hive")
  } finally {
    hive.kill()
    http.close()
  }
})
