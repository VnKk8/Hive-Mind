// Hive for OpenCode. This part only knows when OpenCode does something; what happens then is in ../core.
import type { Plugin } from "@opencode/plugin"
import path from "node:path"
import guide from "../../shared/guide.md"
import type { Agent } from "../core/agent.ts"
import { Hive } from "../core/hive.ts"
import { tools } from "../core/tools.ts"

type Options = {
  url?: string
  token?: string
  /** Only for these projects, by folder name or path. Without it: wherever this plugin is loaded. */
  projects?: string[]
  /** Regular expressions for tests of your own that Hive does not recognise. */
  patterns?: string[]
  /** Before these tools the agent looks once more whether help has arrived. `*` stands for anything. */
  reportTools?: string[]
  allowHttp?: boolean
}

const REPORT_TOOLS = ["*create*issue*", "*create*bug*", "*create*ticket*", "*create*defect*"]
const LOOKS = 3

type State = { hive: Hive; roots: Map<string, string>; voices: Map<string, string>; looks: Map<string, number> }

const wildcard = (pattern: string) => new RegExp(`^${pattern.replace(/[.+?^${}()|[\]\\]/g, "\\$&").replaceAll("*", ".*")}$`, "i")

function included(directory: string, projects?: string[]) {
  if (!projects?.length) return true
  const plain = (p: string) => path.resolve(p).replaceAll("\\", "/").toLowerCase()
  const at = plain(directory)
  return projects.some((p) => (/[\\/]/.test(p) ? at === plain(p) || at.startsWith(`${plain(p)}/`) : at.split("/").includes(p.toLowerCase())))
}

function plain(content: unknown): string {
  if (typeof content === "string") return content
  return Array.isArray(content) ? content.map((part) => (typeof part?.text === "string" ? part.text : "")).join("\n") : ""
}

const plugin: Plugin.Plugin = {
  id: "hive",
  async setup(ctx) {
    const options = ctx.options as Options
    if (!included(ctx.location.directory, options.projects)) return
    const log = (text: string) => console.error(`[hive] ${text}`)
    if (!options.url || !options.token) return log("Not active: the options url and token are missing. See the installation guide.")

    // OpenCode loads a plugin once per folder. All of them share one connection.
    const key = Symbol.for(`hive:${options.url}:${options.token}`)
    const shared = globalThis as unknown as Record<symbol, State | undefined>
    try {
      shared[key] ??= { hive: new Hive({ url: options.url, token: options.token, allowHttp: options.allowHttp, log }), roots: new Map(), voices: new Map(), looks: new Map() }
    } catch (error) {
      return log(`Not active: ${(error as Error).message}`)
    }
    const { hive, roots, voices, looks } = shared[key]
    const patterns = (options.patterns ?? []).flatMap((p) => {
      try {
        return [new RegExp(p, "gm")]
      } catch {
        log(`This pattern is not a valid regular expression: ${p}`)
        return []
      }
    })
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
      return { id, agent: hive.agent(id, { project, kind: "opencode", patterns, log }) }
    }

    // An error in a hook would stop the user's work, so nothing gets out.
    const safely = <E>(run: (event: E) => Promise<void> | void) => async (event: E) => {
      try {
        await run(event)
      } catch (error) {
        log(String((error as Error)?.message ?? error))
      }
    }

    await ctx.session.hook("prompt", safely(async (event) => {
      const { id } = await agentOf(event.sessionID)
      looks.delete(id)
    }))

    await ctx.session.hook("context", safely((event) => void event.system.push({ type: "text", text: `# Hive\n\n${guide}` } as never)))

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

    const before = (options.reportTools ?? REPORT_TOOLS).map(wildcard)
    await ctx.tool.hook("execute.before", async (event) => {
      let news: string[] = []
      await safely(async () => {
        if (event.tool.startsWith("hive_") || !before.some((p) => p.test(event.tool))) return
        const { id } = await agentOf(event.sessionID)
        news = (await hive.known(id)?.lastLook()) ?? []
      })(undefined)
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
      if (!news.length) {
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
      for await (const event of ctx.event.subscribe({ types: ["session.deleted"], signal: gone.signal })) {
        const id = event.data.sessionID
        if (hive.known(id)) hive.remove(id)
        for (const map of [roots, voices, looks]) map.delete(id)
      }
    })().catch(() => {})
    return () => gone.abort()
  },
}

export default plugin
export type { Agent }
