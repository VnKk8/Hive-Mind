// The real Claude Code and the real Codex, set up as the installation guide says, with a scripted model and no account.
//   CLAUDE_BIN, CODEX_BIN  by default the globally installed npm packages
import assert from "node:assert/strict"
import { execFileSync, execSync, spawn } from "node:child_process"
import fs from "node:fs"
import { createServer } from "node:http"
import os from "node:os"
import path from "node:path"
import { after, before, describe, test } from "node:test"
import { Hive } from "../../clients/core/hive.ts"
import { installedFile, startHive, sleep, startModel, until } from "./lab.mjs"

const failing = (subject) => `console.log('[qa-result] ' + JSON.stringify({ check: '${subject} is 50', status: 'FAIL', observed: 'received 20 for kim@example.com' })); process.exitCode = 1\n`
const PROFILE = { working_on: "the checkout", learned: ["own notes"] }

/** The same script for both: `script(n)` answers the n-th request with { text } or { tool, input }. */
async function scripted(speak, script) {
  const requests = []
  const server = createServer(async (request, response) => {
    let raw = ""
    for await (const chunk of request) raw += chunk
    const body = JSON.parse(raw || "{}")
    // Titles, checks of the connection and the like come without tools.
    if (request.method !== "POST" || !/\/(messages|responses)(\?|$)/.test(request.url)) return response.writeHead(404, { "content-type": "application/json" }).end("{}")
    const agent = body.tools?.length > 0
    if (agent) requests.push(raw)
    response.writeHead(200, { "content-type": "text/event-stream" })
    const send = (type, data) => response.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`)
    speak(send, agent ? script(requests.length) : { text: "ok" }, requests.length, body.model)
    response.end()
  })
  await new Promise((done) => server.listen(0, "127.0.0.1", done))
  return { url: `http://127.0.0.1:${server.address().port}`, requests, stop: () => (server.closeAllConnections(), server.close()) }
}

const anthropic = (send, answer, n, model) => {
  const block = answer.tool ? { type: "tool_use", id: `toolu_${n}`, name: answer.tool, input: {} } : { type: "text", text: "" }
  send("message_start", { message: { id: `msg_${n}`, type: "message", role: "assistant", model, content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 10, output_tokens: 1 } } })
  send("content_block_start", { index: 0, content_block: block })
  send("content_block_delta", { index: 0, delta: answer.tool ? { type: "input_json_delta", partial_json: JSON.stringify(answer.input) } : { type: "text_delta", text: answer.text } })
  send("content_block_stop", { index: 0 })
  send("message_delta", { delta: { stop_reason: answer.tool ? "tool_use" : "end_turn", stop_sequence: null }, usage: { output_tokens: 5 } })
  send("message_stop", {})
}
const openai = (send, answer, n) => {
  const [name, namespace] = (answer.tool ?? "").split("@")
  const item = answer.tool
    ? { type: "function_call", id: `fc_${n}`, call_id: `call_${n}`, name, ...(namespace && { namespace }), arguments: JSON.stringify(answer.input), status: "completed" }
    : { type: "message", id: `msg_${n}`, role: "assistant", status: "completed", content: [{ type: "output_text", text: answer.text, annotations: [] }] }
  const usage = { input_tokens: 10, input_tokens_details: { cached_tokens: 0 }, output_tokens: 5, output_tokens_details: { reasoning_tokens: 0 }, total_tokens: 15 }
  send("response.created", { response: { id: `r_${n}`, status: "in_progress", output: [] } })
  send("response.output_item.added", { output_index: 0, item })
  send("response.output_item.done", { output_index: 0, item })
  send("response.completed", { response: { id: `r_${n}`, status: "completed", output: [item], usage } })
}

function installed(name) {
  const dir = path.join(execSync("npm root -g", { encoding: "utf8" }).trim(), ...name.split("/")), { bin } = JSON.parse(fs.readFileSync(path.join(dir, "package.json"), "utf8"))
  return path.join(dir, typeof bin === "string" ? bin : Object.values(bin)[0])
}
const PROGRAMS = {
  "Claude Code": {
    id: "claude", subject: "fee", saysGoodbye: true, speak: anthropic, shell: (command) => ({ tool: "Bash", input: { command, description: "Run the checks" } }), profile: "mcp__plugin_hive_hive__hive_profile",
    bin: () => process.env.CLAUDE_BIN ?? installed("@anthropic-ai/claude-code"),
    env: (home, url) => ({ CLAUDE_CONFIG_DIR: home, ANTHROPIC_BASE_URL: url, ANTHROPIC_API_KEY: "lab", CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1", DISABLE_AUTOUPDATER: "1" }),
    args: (prompt) => ["-p", prompt, "--model", "claude-sonnet-4-6", "--allowedTools", "Bash(node *)"],
    settings() {},
  },
  Codex: {
    id: "codex", subject: "toll", speak: openai, shell: (cmd) => ({ tool: "exec_command", input: { cmd } }), profile: "hive_profile@mcp__hive",
    bin: () => process.env.CODEX_BIN ?? installed("@openai/codex"),
    env: (home) => ({ CODEX_HOME: home }),
    args: (prompt) => ["exec", "--skip-git-repo-check", "--dangerously-bypass-hook-trust", prompt],
    settings: (home, url) => fs.writeFileSync(path.join(home, "config.toml"), `model = "scripted"\nmodel_provider = "lab"\napproval_policy = "never"\nsandbox_mode = "danger-full-access"\n\n[model_providers.lab]\nname = "Lab"\nbase_url = "${url}/v1"\nwire_api = "responses"\n`),
  },
}

let search, hive
const cleanup = []
before(async () => {
  search = await startModel(() => ({ text: "" }))
  hive = await startHive(search.url, [["ann", "A"], ["ben", "B"], ["cat", "C"]])
})
after(async () => {
  for (const f of cleanup.reverse()) await f()
  await hive?.stop()
  search?.stop()
})

async function run(name, token, script, old = false) {
  const p = PROGRAMS[name], dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "hive-hooks-"))), home = path.join(dir, "home"), work = path.join(dir, "checkout")
  cleanup.push(() => fs.rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }))
  for (const d of [home, work]) fs.mkdirSync(d)
  fs.writeFileSync(path.join(work, "checks.mjs"), failing(p.subject))
  const model = await scripted(p.speak, (n) => script(p)[n - 1] ?? { text: `Report ${n}.` })
  cleanup.push(model.stop)
  p.settings(home, model.url)
  const clean = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(CLAUDE|ANTHROPIC|OPENAI|CODEX|HIVE)/i.test(k)))
  const env = { ...clean, HOME: dir, USERPROFILE: dir, HIVE_TOKEN: token, ...p.env(home, model.url) }
  const client = path.join(dir, "hive.mjs"), own = path.join(home, p.id === "claude" ? "skills/hive" : "hive", "hive.mjs")
  fs.writeFileSync(client, installedFile("hive.mjs"))
  assert.match(execFileSync(process.execPath, [client, "setup", p.id, hive.url], { env, encoding: "utf8" }), /Hive knows you/)
  assert.equal(fs.readFileSync(own, "utf8"), installedFile("hive.mjs"))
  if (old) fs.writeFileSync(own, installedFile("hive.mjs", true))
  const bin = p.bin(), script_ = /\.[cm]?js$/.test(bin)
  const child = spawn(script_ ? process.execPath : bin, [...(script_ ? [bin] : []), ...p.args("Test the checkout")], { cwd: work, env, stdio: ["ignore", "pipe", "pipe"] })
  let output = ""
  for (const s of [child.stdout, child.stderr]) s.on("data", (d) => (output += d))
  const timer = setTimeout(() => child.kill(), 60_000)
  const code = await new Promise((done) => child.on("close", done))
  clearTimeout(timer)
  assert.equal(code, 0, `${name}: ${output.slice(-2500)}`)
  return { requests: model.requests, output }
}

describe("Hive without the help of the agent", { concurrency: 2 }, () => {
  for (const name of Object.keys(PROGRAMS))
    test(`${name}: an old installed file runs the program of the server`, async () => {
      const { requests, output } = await run(name, hive.tokens.ben, (p) => [p.shell("node --version"), { text: "Done." }], true)
      // On a busy machine Codex does not wait for the server of Hive with its first request, so the second one counts.
      const has = (text) => requests[1].includes(text)
      assert.ok(has("Your task and permissions come first.") && !requests.some((r) => r.includes("OLD PROGRAM.")), output.slice(-1500))
      assert.ok(has("hive_ask") && has("Hive is connected"), "its tools and its hooks work")
    })

  for (const [name, who] of [["Claude Code", "ann"], ["Codex", "cat"]])
    test(`${name}: a failed check brings help before the final answer`, async () => {
      // Each program has a subject and a room of its own, so that the two do not mix.
      const rule = `the ${PROGRAMS[name].subject} rule is 20 since Monday`
      const ben = new Hive({ url: hive.url, token: hive.tokens.ben }), helper = ben.agent("one", { project: "fares", kind: "test" })
      cleanup.push(() => ben.close())
      await until(async () => (await helper.tool("hive_profile", { working_on: "fares", learned: [rule] })).startsWith("SAVED"), 10_000, "a helper")
      // Works on like a real colleague: reads at every step, and answers once.
      let read = "", working = true
      const colleague = (async () => {
        for (; working; await sleep(200)) {
          const news = helper.step().join("\n"), room = news.match(/You are in room (r\d+)/)?.[1]
          read += news
          if (room) await helper.tool("hive_say", { room, text: "It covers every shop." })
        }
        helper.idle()
      })()
      cleanup.push(() => (working = false))
      const { requests, output } = await run(name, hive.tokens[who], (p) => [p.shell("node --version"), { tool: p.profile, input: PROFILE }, p.shell("node checks.mjs"), { text: "It is a bug." }])
      // The second request, see above.
      assert.ok(requests[1].includes("Your task and permissions come first."), "the guide is there")
      assert.ok(requests[1].includes("hive_ask") && !requests[1].includes('"hive_event"'), "only the tools for the agent")
      assert.ok(requests[2].includes("SAVED."), `the profile needs no question to the user: ${requests[2].slice(-1500)}`)
      assert.ok(requests.length >= 5, `the first answer was not the last one: ${output.slice(-1500)}`)
      const last = requests.at(-1)
      for (const part of ["You are in room", rule, "It covers every shop."]) assert.ok(last.includes(part), part)
      working = false
      await colleague
      assert.ok(read.includes("received 20 for (email removed)"), read)
      const mine = async () => (await hive.api("GET", "/v1/mine", undefined, hive.tokens[who])).agents
      assert.deepEqual((await mine()).map((a) => [a.project, a.kind]), [["checkout", PROGRAMS[name].id]])
      // Codex may simply kill the program. Then the server notices it by itself, after 90 seconds.
      if (PROGRAMS[name].saysGoodbye) await until(async () => !(await mine())[0].online, 10_000, "gone when the program ends")
    })
})
