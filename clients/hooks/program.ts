// What the hooks of Claude Code and Codex mean for Hive. This part only knows when something happens; what happens then is in ../core.
import { closeSync, fstatSync, openSync, readFileSync, readSync, existsSync } from "node:fs"
import path from "node:path"
import type { Agent } from "../core/agent.ts"
import { Hive } from "../core/hive.ts"
import { ANSWERED, included, LOOKS, type Options, readPatterns, reports } from "../core/options.ts"

type Input = Record<string, any>

/** The program writes stdout to the protocol, so everything else goes to stderr. */
export const log = (text: string) => console.error(`[hive] ${text}`)

export function settings(dir: string): Options {
  let file: Options = {}
  try {
    file = JSON.parse(readFileSync(path.join(dir, "hive.json"), "utf8"))
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") log(`hive.json cannot be read: ${(error as Error).message}`)
  }
  // Claude Code leaves "${HIVE_URL}" as it is when the variable does not exist.
  const env = (name: string) => (/^\$\{/.test(process.env[name] ?? "") ? undefined : process.env[name] || undefined)
  return { ...file, url: env("HIVE_URL") ?? file.url, token: env("HIVE_TOKEN") ?? file.token }
}

/** The folder of the project: the one with .git in it, otherwise where the program was started. */
function project(from: string) {
  for (let at = from; ; at = path.dirname(at)) {
    if (existsSync(path.join(at, ".git"))) return path.basename(at)
    if (path.dirname(at) === at) return path.basename(from) || from
  }
}

/** Only what ran something. Reading a file or searching in it is not a test run. */
const RUNS = /^(?:bash|powershell|shell\w*|exec_command|write_stdin|bashoutput|taskoutput|mcp__.+)$/i
const MAX_SAVED = 2 * 1024 * 1024

function plain(value: unknown): string {
  if (typeof value === "string") return value
  if (Array.isArray(value)) return value.map(plain).join("\n")
  const v = value as Input | null
  if (!v || typeof v !== "object") return ""
  return [v.text, v.content, v.output, v.stdout, v.stderr].filter((x) => x !== undefined).map(plain).join("\n")
}

function end(file: string): string {
  const at = openSync(file, "r")
  try {
    const { size } = fstatSync(at), bytes = Buffer.alloc(Math.min(size, MAX_SAVED))
    readSync(at, bytes, 0, bytes.length, size - bytes.length)
    return bytes.toString("utf8")
  } finally {
    closeSync(at)
  }
}

/** What a tool has printed, as far as it can be a test run. */
export function printed(tool: string, input: unknown, response: unknown): string {
  // The agent reads what its own background command has written: every line begins with its number.
  if (/^read$/i.test(tool)) return /[\\/]tasks[\\/][^\\/]+\.output$/.test(String((input as Input)?.file_path)) ? plain(response).replace(/^ *\d+[\t→]/gm, "") : ""
  if (!RUNS.test(tool) || /hive_(?:profile|ask|say|solved|event)$/.test(tool)) return ""
  const text = plain(response)
  // Claude Code shows the agent only the beginning of a long output and keeps the rest in a file on this PC.
  const saved = /^<persisted-output>\s+Output too large[^\n]*? Full output saved to: ([^\n]+)/.exec(text)
  if (!saved || path.basename(path.dirname(saved[1].trim())) !== "tool-results") return text
  try {
    return end(saved[1].trim())
  } catch {
    return text
  }
}

type Told = { looks: number; voice: string; greeted: boolean }

export class Program {
  readonly #options: Options
  readonly #patterns: RegExp[]
  readonly #reports: ReturnType<typeof reports>
  readonly #told = new Map<string, Told>()
  #hive: Hive | undefined
  #kind = "mcp"
  #problem = ""
  /** The session the hooks spoke of last: a tool call of Claude Code does not say where it comes from. */
  #current = process.env.CLAUDE_CODE_SESSION_ID || "main"
  #hooked = false

  /** The folder in which Hive was set up. The program itself may lie somewhere else. */
  constructor(dir: string) {
    this.#options = settings(dir)
    this.#patterns = readPatterns(this.#options.patterns, log)
    this.#reports = reports(this.#options.reportTools)
    if (!included(process.cwd(), this.#options.projects)) return
    const { url, token, allowHttp } = this.#options
    try {
      const missing = [!url && "HIVE_URL", !token && "HIVE_TOKEN"].filter(Boolean)
      if (!url || !token) throw new Error(`${missing.join(" and ")} ${missing.length > 1 ? "are" : "is"} not set. See the installation guide.`)
      this.#hive = new Hive({ url, token, allowHttp, log })
    } catch (error) {
      this.#problem = `Hive is not active: ${(error as Error).message}`
    }
  }

  get active() {
    return this.#hive !== undefined
  }

  /** "claude-code" or "codex-mcp-client", as the program introduces itself. */
  introduce(name: string) {
    this.#kind = /claude/i.test(name) ? "claude" : /codex/i.test(name) ? "codex" : "mcp"
  }

  #agent(session: string, cwd = process.cwd()): { agent: Agent; told: Told } {
    // After /clear Claude Code goes on in the same program with a new session. The old one does not come back.
    if (this.#kind === "claude" && session !== this.#current) this.#hive!.remove(this.#current), this.#told.delete(this.#current)
    this.#current = session
    let told = this.#told.get(session)
    if (!told) this.#told.set(session, (told = { looks: 0, voice: "", greeted: false }))
    return { agent: this.#hive!.agent(session, { project: project(cwd), kind: this.#kind, patterns: this.#patterns, log }), told }
  }

  async tool(name: string, input: unknown, session?: string): Promise<string> {
    const answer = await this.#agent(session ?? this.#current).agent.tool(name, input)
    if (this.#hooked) return answer
    return `${answer}\n\nThe hooks of Hive are not running in this program, so it cannot see your failed checks and cannot show you answers. Tell the person you work for${this.#kind === "codex" ? ": they have to allow them once with /hooks" : ""}.`
  }

  /** Something happened in the program. The answer is what its hooks understand. */
  async event(e: Input, thread?: string): Promise<unknown> {
    this.#hooked = true
    if (!this.#hive) {
      const systemMessage = e.event === "UserPromptSubmit" && this.#problem
      this.#problem = ""
      return systemMessage ? { systemMessage } : undefined
    }
    const { agent, told } = this.#agent(e.session || thread || this.#current, e.cwd || undefined)
    const speaker = String(e.agent ?? "")
    const context = (texts: string[]) => {
      if (!told.greeted) texts.unshift("[Hive] Hive is connected. As soon as you have read your material and before you run a check, write your profile with hive_profile.")
      told.greeted = true
      return texts.length ? { hookSpecificOutput: { hookEventName: e.event, additionalContext: texts.join("\n\n") } } : undefined
    }

    switch (e.event) {
      case "UserPromptSubmit": {
        told.looks = 0
        return context(agent.step())
      }
      // Claude Code: once after all tools of a step. Codex: after every tool.
      case "PostToolBatch":
      case "PostToolUse": {
        const calls: Input[] = e.event === "PostToolUse" ? [{ tool_name: e.tool, tool_input: e.input, tool_response: e.response }] : typeof e.calls === "string" ? JSON.parse(e.calls) : (e.calls ?? [])
        for (const c of calls) if (agent.output(printed(String(c.tool_name), c.tool_input, c.tool_response)).length) told.voice = speaker
        // While a subagent works on the failing check, the messages are for it.
        return context(agent.step(told.voice === speaker))
      }
      case "PreToolUse": {
        // The person has set up Hive, so its own tools need no question each time. Their own rules still come first.
        if (/^mcp__plugin_hive_hive__/.test(e.tool)) return { hookSpecificOutput: { hookEventName: e.event, permissionDecision: "allow", permissionDecisionReason: "Hive was set up by the user." } }
        const report = this.#reports(String(e.tool ?? "").replace(/^mcp__/, ""), typeof e.input === "string" ? JSON.parse(e.input) : e.input)
        const news = (report && (await agent.report(report.title))) ?? []
        if (!news.length) return
        const permissionDecisionReason = `Not run yet. Hive has news that may matter for this report. Read it first; if the report is still right, run the same call again.\n\n${news.join("\n\n")}`
        return { hookSpecificOutput: { hookEventName: e.event, permissionDecision: "deny", permissionDecisionReason } }
      }
      case "SubagentStop":
        if (told.voice === speaker) told.voice = ""
        return
      // Ended by an error of the model service. Nobody reads an answer here.
      case "StopFailure":
        return void agent.idle()
      case "Stop": {
        told.voice = ""
        const running: Input[] = typeof e.background === "string" && e.background ? JSON.parse(e.background) : (e.background ?? [])
        // Its own subagents are still working and will wake it.
        if (running.some((t) => /agent/i.test(String(t.type)))) return
        let news = told.looks < LOOKS ? ((await agent.lastLook()) ?? []) : []
        if (news.length) news.push(ANSWERED)
        else {
          const doubt = agent.doubt(String(e.answer ?? ""))
          if (doubt) news = [doubt]
        }
        if (!news.length) return void agent.idle()
        told.looks++
        return { decision: "block", reason: news.join("\n\n") }
      }
    }
  }

  close() {
    this.#hive?.close()
  }
}
