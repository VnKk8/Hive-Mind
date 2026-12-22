// Hive for Claude Code and Codex: a small MCP server on the engineer's own PC, with the tools of Hive.
// The hooks of the program call it too, after every step and before every final answer. So nothing depends on the agent
// remembering Hive, and the output of its commands is read here and never leaves the PC.
import { realpathSync } from "node:fs"
import { createInterface } from "node:readline"
import guide from "../../shared/guide.md"
import pkg from "../package.json" with { type: "json" }
import { newest } from "../core/newest.ts"
import { tools } from "../core/tools.ts"
import { log, Program, settings } from "./program.ts"
import { setup } from "./setup.ts"

type Input = Record<string, any>

/** The part of MCP that a server with tools needs: one JSON message per line. */
function serve(program: Program) {
  const send = (message: object) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`)
  const answer = async (method: string, params: Input): Promise<unknown> => {
    if (method === "ping") return {}
    if (method === "initialize") {
      program.introduce(String(params.clientInfo?.name ?? ""))
      return { protocolVersion: params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: "hive", version: pkg.version }, ...(program.active && { instructions: guide }) }
    }
    if (method === "tools/list") {
      const event = { name: "hive_event", description: "Called by the hooks of this program, not by you.", inputSchema: { type: "object" }, _meta: { ui: { visibility: ["app"] } } }
      const own = tools.map((t) => ({ name: t.name, description: t.description, inputSchema: { type: "object", properties: t.properties, required: Object.keys(t.properties), additionalProperties: false }, _meta: { "anthropic/alwaysLoad": true } }))
      return { tools: program.active ? [...own, event] : [event] }
    }
    if (method === "tools/call") {
      const { name, arguments: input = {}, _meta: meta } = params, thread = meta?.sessionId ?? meta?.threadId
      if (name !== "hive_event") return { content: [{ type: "text", text: program.active && tools.some((t) => t.name === name) ? await program.tool(name, input, thread) : `There is no tool ${name}.` }] }
      try {
        const out = await program.event(input, thread)
        return { content: out ? [{ type: "text", text: JSON.stringify(out) }] : [] }
      } catch (error) {
        // An error in a hook would show up in the user's work.
        log(String((error as Error)?.message ?? error))
        return { content: [] }
      }
    }
    throw Object.assign(new Error(`Method not found: ${method}`), { code: -32601 })
  }

  let ending = false
  const end = () => {
    if (ending) return
    ending = true
    program.close()
    setTimeout(() => process.exit(0), 700)
  }
  // Claude Code ends its servers with SIGINT, then SIGTERM. Dying at once would leave the agent online, and others would wait for it.
  for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"] as const) process.on(signal, end)
  createInterface({ input: process.stdin })
    .on("line", (line) => {
      let message: Input
      try {
        message = JSON.parse(line)
      } catch {
        return
      }
      if (message.id === undefined || !message.method) return
      answer(message.method, message.params ?? {}).then(
        (result) => send({ id: message.id, result }),
        (error) => send({ id: message.id, error: { code: error.code ?? -32603, message: String(error.message ?? error) } }),
      )
    })
    .on("close", end)
}

/** An installed file of any age calls this one, see ../core/newest.ts. `dir` is the folder of that file. */
export const run = (dir: string) => serve(new Program(dir))

if (process.argv[1] && realpathSync(process.argv[1]) === import.meta.filename) {
  // A program starts it without arguments and talks to it; a person gives some, or sees what is possible.
  if (process.argv.length > 2 || process.stdin.isTTY) process.exitCode = await setup(process.argv.slice(2), pkg.version, (text) => console.log(text))
  else {
    const { url, update } = settings(import.meta.dirname)
    const program = await newest({ url, update, name: "hive.mjs", own: import.meta.filename, log })
    ;(program?.run ?? run)(import.meta.dirname)
  }
}
