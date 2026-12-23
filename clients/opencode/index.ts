// Hive for OpenCode. This part only knows when OpenCode does something; what happens then is in ../core.
import type { Plugin } from "@opencode/plugin"
import path from "node:path"
import guide from "../../shared/guide.md"
import pkg from "../package.json" with { type: "json" }
import type { Agent } from "../core/agent.ts"
import type { Quiet } from "../core/helper.ts"
import { Hive } from "../core/hive.ts"
import { start } from "../core/newest.ts"
import { ANSWERED, included, LOOKS, type Options, readPatterns, reports } from "../core/options.ts"
import { tools } from "../core/tools.ts"

type State = { hive: Hive; roots: Map<string, string>; voices: Map<string, string>; looks: Map<string, number> }

function plain(content: unknown): string {
  if (typeof content === "string") return content
  return Array.isArray(content) ? content.map((part) => (typeof part?.text === "string" ? part.text : "")).join("\n") : ""
}

type Setup = Plugin.Plugin["setup"]
const log = (text: string) => console.error(`[hive] ${text}`)

/** An installed file of any age calls this one, see ../core/newest.ts. */
export const run: Setup = async (ctx) => {
  const options = ctx.options as Options
  if (!options.url || !options.token) return log("Not active: the options url and token are missing. See the installation guide.")

  // OpenCode loads a plugin once per folder. All of them share one connection, but never with another version.
  const key = Symbol.for(`hive:${pkg.version}:${options.url}:${options.token}`)
  const shared = globalThis as unknown as Record<symbol, State | undefined>
  try {
    shared[key] ??= { hive: new Hive({ url: options.url, token: options.token, allowHttp: options.allowHttp, log }), roots: new Map(), voices: new Map(), looks: new Map() }
  } catch (error) {
    return log(`Not active: ${(error as Error).message}`)
  }
  const { hive, roots, voices, looks } = shared[key]
  const patterns = readPatterns(options.patterns, log)
  const project = path.basename(ctx.location.project.directory && ctx.location.project.directory !== "/" ? ctx.location.project.directory : ctx.location.directory)

  /** A subagent speaks for the agent that started it. */
  const root = async (sessionID: string): Promise<string> => {
    let at = sessionID
    const known = roots.get(at)
    if (known) return known
    for (let i = 0; i < 10; i++) {
      const { parentID } = await ctx.session.get({ sessionID: at as never })
      if (!parentID) break
      at = parentID
    }
    roots.set(sessionID, at)
    return at
  }
  const agentOf = async (sessionID: string) => {
    const id = await root(sessionID)
    return { id, agent: hive.agent(id, { project, kind: "opencode", patterns, quiet: quiet(id as never), log }) }
  }
  /** Neither of the two starts the agent or keeps its person waiting. The line is shown at once, the text comes along with the next prompt. */
  const quiet = (sessionID: never): Quiet => ({
    think: async (prompt, signal) => (await ctx.session.generate({ sessionID, prompt }, { signal })).text,
    notify: async (text, line) => void (await ctx.session.synthetic({ sessionID, text, description: `Hive: ${line}`, metadata: { hive: true }, resume: false })),
  })

  // An error in a hook would stop the user's work, so nothing gets out.
  const safely = <E>(run: (event: E) => Promise<void> | void) => async (event: E) => {
    try {
      await run(event)
    } catch (error) {
      log(String((error as Error)?.message ?? error))
    }
  }

  await ctx.session.hook("prompt", safely(async (event) => {
    const { id, agent } = await agentOf(event.sessionID)
    looks.delete(id)
    if (id === event.sessionID) agent.release()
  }))

  // The side answers get the same words, so that the model can reuse what it has read of the session already.
  for (const kind of ["context", "generate"] as const)
    await ctx.session.hook(kind, safely((event: { system: unknown[] }) => void event.system.push({ type: "text", text: `# Hive\n\n${guide}` })))

  await ctx.session.hook("experimental.step", safely(async (event) => {
    const { id, agent } = await agentOf(event.sessionID)
    // While a subagent works on the failing check, the messages are for it.
    const reads = (voices.get(id) ?? id) === event.sessionID
    for (const text of agent.step(reads)) event.messages.push({ text, description: "Hive", metadata: { hive: true } })
  }))

  await ctx.tool.hook("execute.after", safely(async (event) => {
    if (event.tool.startsWith("hive_")) return
    const text = event.status === "completed" ? plain(event.result.content) : (event.error?.message ?? "")
    // Reading a file or searching in it is not a test run.
    if (!text || /^(read|grep|glob|list|webfetch|websearch|edit|write|patch|todo.*|task|subagent)$/i.test(event.tool)) return
    const { id, agent } = await agentOf(event.sessionID)
    if (agent.output(text).length) voices.set(id, event.sessionID)
  }))

  const reported = reports(options.reportTools)
  await ctx.tool.hook("execute.before", async (event) => {
    let news: string[] | undefined = []
    await safely(async () => {
      const report = reported(event.tool, event.input)
      if (report) news = await (await agentOf(event.sessionID)).agent.report(report.title)
    })(undefined)
    if (!news) throw new Error("Not run yet. Your user has written something in the meantime. Read it first; if the report is still right, run the same call again.")
    if (news.length) throw new Error(`Not run yet. Hive has news that may matter for this report. Read it first; if the report is still right, run the same call again.\n\n${news.join("\n\n")}`)
  })

  await ctx.session.hook("experimental.idle", safely(async (event) => {
    const { id, agent } = await agentOf(event.sessionID)
    if (id !== event.sessionID) return void (voices.get(id) === event.sessionID && voices.delete(id))
    voices.delete(id)
    // Its own subagents are still working and will wake it.
    if (event.background.some((b) => b.sessionID === id && b.kind === "subagent")) return
    const n = looks.get(id) ?? 0
    let news = n < LOOKS ? await agent.lastLook() : []
    if (!news) return
    if (news.length) news.push(ANSWERED)
    else {
      const last = (await ctx.session.context({ sessionID: event.sessionID })).findLast((m) => m.type === "assistant")
      const doubt = agent.doubt(last?.type === "assistant" ? plain(last.content.filter((c) => c.type === "text")) : "")
      if (doubt) news = [doubt]
    }
    if (!news.length) return agent.idle()
    looks.set(id, n + 1)
    await ctx.session.synthetic({ sessionID: event.sessionID, text: news.join("\n\n"), description: "Hive", metadata: { hive: true } })
  }))

  await ctx.tool.transform((editor) => {
    for (const tool of tools)
      editor.add({
        name: tool.name,
        description: tool.description,
        options: { codemode: false },
        input: { type: "object", properties: tool.properties, required: Object.keys(tool.properties), additionalProperties: false } as never,
        execute: async (input: unknown, context) => {
          const { agent } = await agentOf(context.sessionID)
          return { content: await agent.tool(tool.name, input) }
        },
      })
  })

  const gone = new AbortController()
  void (async () => {
    for await (const event of ctx.event.subscribe({ types: ["session.deleted", "session.inbox.enqueued", "session.execution.interrupted", "session.execution.failed"], signal: gone.signal })) {
      const id = event.data.sessionID
      if (event.type === "session.inbox.enqueued") {
        // Its person wants something else than a prompt, like /compact.
        if (event.data.item.type !== "synthetic") hive.known(id)?.release()
        continue
      }
      if (event.type !== "session.deleted") {
        // The idle hook does not run now. A subagent that has stopped reads nothing for its agent any more.
        for (const [of, voice] of voices) if (of === id || voice === id) voices.delete(of)
        // Stopped by its person or by an error. It does not go on by itself, so nobody waits for it, and Hive does not start it.
        hive.known(id)?.release()
        hive.known(id)?.idle()
        continue
      }
      if (hive.known(id)) hive.remove(id)
      for (const map of [roots, voices, looks]) map.delete(id)
    }
  })().catch(() => {})
  return () => gone.abort()
}

const plugin: Plugin.Plugin = {
  id: "hive",
  async setup(ctx) {
    const { url, projects, update } = ctx.options as Options
    if (!included(ctx.location.directory, projects)) return
    return start({ url, update, name: "opencode.js", log }, run, ctx)
  },
}

export default plugin
export type { Agent }
