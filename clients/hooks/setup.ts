// Puts Hive into Claude Code or Codex, and takes it out again:
//   node hive.mjs setup claude https://hive.example.com
//   node hive.mjs remove claude
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import os from "node:os"
import path from "node:path"
import { checkUrl } from "../core/connection.ts"
import { kept } from "../core/newest.ts"

const FILE = "hive.mjs"
/** Longer than the last look, which takes up to 45 seconds. */
const TIMEOUT = 90
type Values = Record<string, string>

/** Which moments Hive needs, and what it has to know about them. */
const call = (server: string, event: string, values: Values, matcher?: string) => ({
  ...(matcher && { matcher }),
  hooks: [{ type: "mcp_tool", server, tool: "hive_event", timeout: TIMEOUT, input: { event, session: "${session_id}", cwd: "${cwd}", ...values } }],
})

export function claudePlugin(version: string) {
  const on = (event: string, values: Values = {}, matcher?: string) => ({ [event]: [call("plugin:hive:hive", event, values, matcher)] })
  return {
    name: "hive", version, description: "Connects your agent with the agents of your colleagues.", license: "MIT",
    author: { name: "VnKk8", url: "https://github.com/VnKk8/QA-Hive-Mind" },
    mcpServers: { hive: { command: "node", args: [`\${CLAUDE_PLUGIN_ROOT}/${FILE}`], env: { HIVE_TOKEN: "${HIVE_TOKEN:-}" } } },
    hooks: {
      ...on("UserPromptSubmit"),
      ...on("PreToolUse", { tool: "${tool_name}", input: "${tool_input}" }, "Bash|PowerShell|mcp__.*"),
      ...on("PostToolBatch", { agent: "${agent_id}", calls: "${tool_calls}" }),
      ...on("SubagentStop", { agent: "${agent_id}" }),
      ...on("Stop", { answer: "${last_assistant_message}", background: "${background_tasks}" }),
      ...on("StopFailure"),
    },
  }
}

const BEGIN = "# >>> Hive (written by hive.mjs, change nothing between these lines)", END = "# <<< Hive"
const NOT_LAZY = "mcp_lazy_stdio_startup = false # Hive: its hooks need the server from the start"

export function codexBlock(file: string) {
  const on = (event: string, values: Values = {}, matcher?: string) => {
    const { hooks: [hook] } = call("hive", event, values, matcher), { input, ...rest } = hook
    const inline = Object.entries(input).map(([k, v]) => `${k} = ${JSON.stringify(v)}`).join(", ")
    return [`[[hooks.${event}]]`, ...(matcher ? [`matcher = ${JSON.stringify(matcher)}`] : []), `[[hooks.${event}.hooks]]`, ...Object.entries(rest).map(([k, v]) => `${k} = ${JSON.stringify(v)}`), `input = { ${inline} }`].join("\n")
  }
  return [
    BEGIN,
    `[mcp_servers.hive]\ncommand = "node"\nargs = [${JSON.stringify(file.replaceAll("\\", "/"))}]\nenv_vars = ["HIVE_TOKEN", "HIVE_URL"]\ntool_timeout_sec = ${TIMEOUT}\ndefault_tools_approval_mode = "approve"`,
    on("UserPromptSubmit"),
    on("PreToolUse", { tool: "${tool_name}", input: "${tool_input}" }, "^(Bash|mcp__.*)$"),
    on("PostToolUse", { tool: "${tool_name}", input: "${tool_input}", response: "${tool_response}" }),
    on("Stop", { answer: "${last_assistant_message}" }),
    END,
  ].join("\n\n")
}

/** The settings without what Hive has written. Everything else stays as it is. */
export function withoutHive(config: string) {
  const from = config.indexOf(BEGIN), to = config.indexOf(END, from)
  const after = config.slice(to + END.length).trim()
  const rest = from < 0 || to < 0 ? config : `${config.slice(0, from).trimEnd()}\n${after && `\n${after}\n`}`
  return rest.split("\n").filter((l) => l.trim() !== NOT_LAZY).join("\n").replace(/^\s+$/, "")
}

export function withHive(config: string, file: string) {
  let own = withoutHive(config)
  if (/^\s*\[\s*mcp_servers\s*\.\s*"?hive"?\s*\]/m.test(own)) throw new Error("There is already an MCP server called hive in config.toml. Remove its section first, then run this again.")
  const eol = own.includes("\r\n") ? "\r\n" : "\n"
  // A table may exist only once in this format, so the line goes into the one that is there.
  const set = /^\s*(?:features\s*\.\s*)?mcp_lazy_stdio_startup\s*=/m.test(own)
  if (!set && /^\s*\[\s*features\s*\][^\n]*$/m.test(own)) own = own.replace(/^\s*\[\s*features\s*\][^\r\n]*$/m, (l) => `${l}${eol}${NOT_LAZY}`)
  else if (!set && !/^\s*features\s*[.=]/m.test(own)) return [own.trimEnd(), codexBlock(file).replace(`${BEGIN}\n`, `${BEGIN}\n\n[features]\n${NOT_LAZY}\n`)].filter(Boolean).join("\n\n").replace(/\r?\n/g, eol) + eol
  return [own.trimEnd(), codexBlock(file)].filter(Boolean).join("\n\n").replace(/\r?\n/g, eol) + eol
}

const home = {
  claude: () => path.join(process.env.CLAUDE_CONFIG_DIR || path.join(os.homedir(), ".claude"), "skills", "hive"),
  codex: () => path.join(process.env.CODEX_HOME || path.join(os.homedir(), ".codex"), "hive"),
}
const settingsOf = (dir: string) => path.join(path.dirname(dir), "config.toml")
const text = (file: string) => (existsSync(file) ? readFileSync(file, "utf8") : "")

async function signIn(url: string, say: (text: string) => void) {
  const token = process.env.HIVE_TOKEN
  if (!token) return say("Next: store your token in the environment variable HIVE_TOKEN. The page Connect on your Hive server shows how.")
  try {
    const r = await fetch(`${url}/v1/me`, { headers: { authorization: `Bearer ${token}` }, redirect: "error", signal: AbortSignal.timeout(10_000) })
    if (r.status === 401) return say("Hive does not accept the token in HIVE_TOKEN. Ask your admin for a new one.")
    if (!r.ok) return say(`The Hive server answered with an error (${r.status}).`)
    const me = await r.json()
    say(`Hive knows you: ${me.name}, team ${me.team}.`)
  } catch {
    say(`${url} cannot be reached from here right now.`)
  }
}

export async function setup(args: string[], version: string, say: (text: string) => void): Promise<number> {
  const [what, program, address] = args, own = import.meta.filename
  if (!["setup", "remove"].includes(what) || (program !== "claude" && program !== "codex") || (what === "setup" && !address)) {
    say(`Usage:\n  node ${FILE} setup claude|codex https://<your Hive server>\n  node ${FILE} remove claude|codex`)
    return 2
  }
  const dir = home[program](), config = settingsOf(dir)
  try {
    if (what === "remove") {
      if (program === "codex" && existsSync(config)) writeFileSync(config, withoutHive(text(config)))
      try {
        rmSync(kept(JSON.parse(text(path.join(dir, "hive.json"))).url, FILE), { recursive: true, force: true })
      } catch {
        // No settings or damaged ones: then nobody knows where the copies are, and nothing starts them any more.
      }
      rmSync(dir, { recursive: true, force: true })
      say(`Hive is removed from ${program === "claude" ? "Claude Code" : "Codex"}.`)
      return 0
    }
    // The settings of the person stay when Hive is updated.
    const file = path.join(dir, "hive.json"), before = JSON.parse(text(file) || "{}")
    const url = checkUrl(address, before.allowHttp)
    const settings = program === "codex" ? withHive(text(config), path.join(dir, FILE)) : ""
    mkdirSync(path.join(dir, program === "claude" ? ".claude-plugin" : ""), { recursive: true })
    if (path.resolve(own) !== path.join(dir, FILE)) copyFileSync(own, path.join(dir, FILE))
    writeFileSync(file, `${JSON.stringify({ ...before, url }, null, 2)}\n`)
    if (program === "claude") writeFileSync(path.join(dir, ".claude-plugin", "plugin.json"), `${JSON.stringify(claudePlugin(version), null, 2)}\n`)
    else writeFileSync(config, settings)
    say(`Hive ${version} is set up in ${dir}.`)
    await signIn(url, say)
    say(program === "claude" ? "Start Claude Code again. You do not have to do anything else." : "Start Codex again and allow the hooks of Hive once with /hooks. Without them it cannot see your failed checks.")
    return 0
  } catch (error) {
    say(`Nothing was changed: ${(error as Error).message}`)
    return 1
  }
}
