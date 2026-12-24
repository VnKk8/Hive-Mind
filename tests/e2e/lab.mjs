// A real Hive server, a real OpenCode with a home of its own, and a scripted model for both.
//   HIVE_BIN      the server, by default server/target/debug/hive or server/target/release/hive. A command with arguments works too.
//   OPENCODE_BIN  by default the globally installed @opencode/cli
//   HIVE_CLIENTS  folder with the installed files, by default clients/dist. For files of an older version against the server of now.
import { execFileSync, execSync, spawn } from "node:child_process"
import { randomBytes } from "node:crypto"
import fs from "node:fs"
import { createServer } from "node:http"
import net from "node:net"
import os from "node:os"
import path from "node:path"

const root = path.resolve(import.meta.dirname, "../..")
export const say = (text) => ({ text })
export const call = (name, input) => ({ call: { name, input } })
export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

export async function until(check, ms, what) {
  const end = Date.now() + ms
  let last
  while (Date.now() < end) {
    try {
      const value = await check()
      if (value) return value
    } catch (error) {
      last = error
    }
    await sleep(100)
  }
  throw new Error(`Timed out after ${ms} ms: ${typeof what === "function" ? what() : what}${last ? ` (${last.message})` : ""}`)
}

const freePort = () =>
  new Promise((resolve, reject) => {
    const probe = net.createServer().on("error", reject)
    probe.listen(0, "127.0.0.1", () => {
      const { port } = probe.address()
      probe.close(() => resolve(port))
    })
  })

/** `script(sessionID, n, messages)` answers the n-th request of an agent. For Hive's search, which needs 6 seconds for "a slow search", "the fee rule ..." fits every check with the word "fee", and everybody who works on "the fee feature" does the same.
 *  `aside(sessionID, messages)` answers for an agent that has finished, by default with nothing to say. */
export async function startModel(script, aside = () => '{"say":[],"solved":[],"tell":""}') {
  const requests = [], asides = [], counts = new Map()
  const server = createServer(async (request, response) => {
    let raw = ""
    for await (const chunk of request) raw += chunk
    const body = JSON.parse(raw || "{}"), prompt = body.messages?.at(-1)?.content
    if (typeof prompt === "string" && prompt.startsWith("Agents online now:")) {
      if (/^- s\d+\/p\d+: .*a slow search/m.test(prompt)) await sleep(6000)
      const rules = [...prompt.matchAll(/^\(([smk]\d+\.\d+)\) knows: .*?(\w+) rule/gm)]
      const fits = Object.fromEntries([...prompt.matchAll(/^- (s\d+\/p\d+): (.*)/gm)].map((m) => [m[1], { exact: rules.filter((r) => m[2].includes(r[2])).map((r) => r[1]), maybe: [] }]))
      return response.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ choices: [{ message: { content: JSON.stringify({ lines: {}, fits }) } }], usage: { total_tokens: 100 } }))
    }
    if (typeof prompt === "string" && prompt.startsWith("Agents at work right now:")) {
      const [others, me] = prompt.split("\n----\n"), feature = me.match(/the \w+ feature/)?.[0]
      const same = feature ? [...others.matchAll(/^\[(s\d+)\] (.*)/gm)].filter((m) => m[2].includes(feature)).map((m) => m[1]) : []
      return response.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ choices: [{ message: { content: JSON.stringify({ close: {}, same }) } }], usage: { total_tokens: 100 } }))
    }
    const id = request.headers["x-opencode-session-id"], side = typeof prompt === "string" && prompt.startsWith("[Hive] You have finished"), agent = !side && body.tools?.length > 0
    if (side) asides.push({ id, messages: body.messages })
    const n = agent ? (counts.get(id) ?? 0) + 1 : 0
    if (agent) counts.set(id, n), requests.push({ id, n, messages: body.messages, tools: body.tools.map((t) => t.function?.name) })
    const answer = side ? say(await aside(id, body.messages)) : agent ? await script(id, n, body.messages) : say("A title")
    response.writeHead(200, { "content-type": "text/event-stream" })
    const send = (delta, finish_reason = null) => response.write(`data: ${JSON.stringify({ id: "c", object: "chat.completion.chunk", created: 1, model: body.model, choices: [{ index: 0, delta, finish_reason }] })}\n\n`)
    if (answer.call) send({ role: "assistant", tool_calls: [{ index: 0, id: `call_${requests.length}_${n}`, type: "function", function: { name: answer.call.name, arguments: JSON.stringify(answer.call.input) } }] }), send({}, "tool_calls")
    else send({ role: "assistant", content: answer.text }), send({}, "stop")
    response.end("data: [DONE]\n\n")
  })
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve))
  return {
    url: `http://127.0.0.1:${server.address().port}/v1`, requests, asides,
    of: (id) => requests.filter((r) => r.id === id),
    stop: () => (server.closeAllConnections(), server.close()),
  }
}

function program(command, args, options) {
  const child = spawn(command, args, { stdio: ["ignore", "pipe", "pipe"], ...options })
  let output = ""
  child.stdout.on("data", (d) => (output += d))
  child.stderr.on("data", (d) => (output += d))
  const exited = new Promise((resolve) => child.on("exit", resolve))
  return { child, output: () => output, stop: async () => (child.kill(), Promise.race([exited, sleep(5000)])) }
}

function builtHive() {
  const built = ["debug", "release"].map((kind) => path.join(root, "server/target", kind, process.platform === "win32" ? "hive.exe" : "hive"))
  const found = built.find((file) => fs.existsSync(file))
  if (!found) throw new Error("There is no server yet. Build it with cargo build in the folder server, or set HIVE_BIN.")
  return found
}

/** `model`: the address of a scripted model, or { url, model, key } of a real one. */
export async function startHive(model, people, llm = "") {
  const { url: modelUrl, model: named = "scripted", key = "" } = typeof model === "string" ? { url: model } : model
  // Settings of the person who runs the tests stay out. The key is only in the memory of the server.
  const env = { ...Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^HIVE_(LLM|DATA|LISTEN|BEHIND)/i.test(k))), ...(key && { HIVE_LLM_API_KEY: key }) }
  const [command, ...first] = process.env.HIVE_BIN ? process.env.HIVE_BIN.split(" ") : [builtHive()]
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "hive-server-"))), port = await freePort()
  fs.writeFileSync(path.join(dir, "hive.toml"), `[server]\nlisten = "127.0.0.1:${port}"\ndata = "data"\n\n[llm]\nurl = "${modelUrl}"\nmodel = "${named}"\n${llm}`)
  const [admin, ...others] = people
  const token = execFileSync(command, [...first, "init", "--name", admin[0], "--team", admin[1]], { cwd: dir, encoding: "utf8", env }).match(/hive_\S+/)[0]
  const run = program(command, [...first, "serve"], { cwd: dir, env }), url = `http://127.0.0.1:${port}`
  await until(async () => (await fetch(`${url}/healthz`)).ok, 15_000, () => `Hive does not start: ${run.output()}`)
  const api = async (method, route, body, as = token) => {
    const r = await fetch(url + route, { method, headers: { authorization: `Bearer ${as}`, "content-type": "application/json" }, body: body && JSON.stringify(body) })
    if (!r.ok) throw new Error(`${method} ${route}: ${r.status} ${await r.text()}`)
    return r.status === 204 ? undefined : r.json()
  }
  const tokens = { [admin[0]]: token }
  for (const [name, team] of others) {
    if (!(await api("GET", "/v1/admin/people")).teams.some((t) => t.name === team)) await api("POST", "/v1/admin/teams", { name: team })
    tokens[name] = (await api("POST", "/v1/admin/people", { name, team })).token
  }
  return { url, api, tokens, output: run.output, stop: async () => (await run.stop(), await until(() => (fs.rmSync(dir, { recursive: true, force: true }), true), 10_000, "removing the server folder")) }
}

/** The package names its program itself: it is called opencode.exe on Linux and macOS too. */
function installedOpenCode() {
  const dir = path.join(execSync("npm root -g", { encoding: "utf8" }).trim(), "@opencode", "cli")
  return path.join(dir, JSON.parse(fs.readFileSync(path.join(dir, "package.json"), "utf8")).bin.opencode)
}

/** The file as somebody installed it, `old` as one from long ago that must not be the one that runs. */
export function installedFile(name, old = false) {
  const text = fs.readFileSync(path.join(process.env.HIVE_CLIENTS ?? path.join(root, "clients/dist"), name), "utf8")
  return old ? text.replace(/^\/\/ Hive \S+/, "// Hive 0.0.1").replace("Your task and permissions come first.", "OLD PROGRAM.") : text
}

export async function startOpenCode({ old, hive, token, model, key = "lab", models = { scripted: { name: "Scripted", limit: { context: 200000, output: 8000 } } }, options = {}, plugins = {}, permissions = [{ action: "*", resource: "*", effect: "allow" }] }) {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "hive-opencode-"))), home = path.join(dir, "home"), config = path.join(dir, "config", "opencode")
  for (const d of [home, path.join(config, "hive")]) fs.mkdirSync(d, { recursive: true })
  // Installed the way the installation guide says it.
  fs.writeFileSync(path.join(config, "hive", "index.js"), installedFile("opencode.js", old))
  for (const [name, code] of Object.entries(plugins)) fs.mkdirSync(path.join(config, name)), fs.writeFileSync(path.join(config, name, "index.js"), code)
  fs.writeFileSync(path.join(config, "opencode.json"), JSON.stringify({
    $schema: "https://opencode.ai/config.json", share: "disabled", model: `lab/${Object.keys(models)[0]}`,
    plugins: [{ package: "./hive", options: { url: hive, token: "{env:HIVE_TOKEN}", ...options } }, ...Object.keys(plugins).map((n) => `./${n}`)],
    providers: { lab: { name: "Lab", package: "@opencode/ai/providers/openai-compatible", settings: { baseURL: model, apiKey: "{env:LAB_KEY}" }, models } },
    permissions,
  }, null, 2))
  const port = await freePort(), password = randomBytes(18).toString("base64url")
  const bin = process.env.OPENCODE_BIN ?? installedOpenCode()
  const clean = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(OPENCODE|XDG|HIVE)_/i.test(k)))
  const at = (name) => path.join(dir, name)
  const run = program(bin, ["serve", "--hostname", "127.0.0.1", "--port", String(port)], {
    cwd: home,
    env: { ...clean, HIVE_TOKEN: token, LAB_KEY: key, HOME: home, USERPROFILE: home, OPENCODE_TEST_HOME: home, OPENCODE_DB: at("opencode.db"), OPENCODE_PASSWORD: password, OPENCODE_DISABLE_MODELS_FETCH: "1", XDG_CACHE_HOME: at("cache"), XDG_CONFIG_HOME: at("config"), XDG_DATA_HOME: at("data"), XDG_STATE_HOME: at("state") },
  })
  const authorization = `Basic ${Buffer.from(`opencode:${password}`).toString("base64")}`
  const api = async (method, route, body) => {
    const r = await fetch(`http://127.0.0.1:${port}${route}`, { method, headers: { authorization, "content-type": "application/json" }, body: body && JSON.stringify(body), signal: AbortSignal.timeout(60_000) })
    const text = await r.text()
    if (!r.ok) throw new Error(`${method} ${route}: ${r.status} ${text.slice(0, 400)}`)
    return text ? JSON.parse(text) : undefined
  }
  await until(() => api("GET", "/api/info"), 30_000, () => `OpenCode does not start: ${run.output().slice(-1500)}`)
  return {
    dir, api, output: run.output,
    folder: (name) => (fs.mkdirSync(path.join(dir, "work", name), { recursive: true }), path.join(dir, "work", name)),
    async open(folder) { return (await api("POST", "/api/session", { location: { directory: this.folder(folder) } })).data.id },
    prompt: (id, text) => api("POST", `/api/session/${id}/prompt`, { text }),
    idle: (id, ms = 60_000) => until(async () => !(id in ((await api("GET", "/api/session/active")).data ?? {})), ms, `${id} is still working`),
    stop: async () => (await run.stop(), await until(() => (fs.rmSync(dir, { recursive: true, force: true }), true), 15_000, "removing the OpenCode folder")),
  }
}
