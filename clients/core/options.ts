// What a person can set, the same for every program.
import path from "node:path"

export type Options = {
  url?: string
  token?: string
  /** Only for these projects, by folder name or path. Without it: everywhere. */
  projects?: string[]
  /** Regular expressions for tests of your own that Hive does not recognise. */
  patterns?: string[]
  /** Before these tools the agent looks once more whether help has arrived. `*` stands for anything. */
  reportTools?: string[]
  allowHttp?: boolean
  /** false: always run the installed file, not the program of the server. */
  update?: boolean
}

/** How often in a row Hive lets an agent go on that wanted to finish. */
export const LOOKS = 3
/** Said along with what wakes an agent that wanted to finish. */
export const ANSWERED = "[Hive] You have already given your answer, and the user has read it. If this does not change it, do not repeat it: finish with one short sentence."

export function included(directory: string, projects?: string[]) {
  if (!projects?.length) return true
  const plain = (p: string) => path.resolve(p).replaceAll("\\", "/").toLowerCase()
  const at = plain(directory)
  return projects.some((p) => (/[\\/]/.test(p) ? at === plain(p) || at.startsWith(`${plain(p)}/`) : at.split("/").includes(p.toLowerCase())))
}

export function readPatterns(patterns: string[] | undefined, log: (text: string) => void): RegExp[] {
  return (patterns ?? []).flatMap((p) => {
    try {
      return [new RegExp(p, "gm")]
    } catch {
      log(`This pattern is not a valid regular expression: ${p}`)
      return []
    }
  })
}

const REPORT_TOOLS = ["*create*issue*", "*create*bug*", "*create*ticket*", "*create*defect*"]
/** The same from the command line: gh issue create, glab issue create, jira issue create, az boards work-item create. */
const REPORT_COMMAND = /(?:^|[\s;&|(])(?:gh|glab|jira|acli|az)(?:\.exe)?\s(?:[^\n;&|]*\s)?(?:issues?|bugs?|tickets?|work-?items?)\s(?:[^\n;&|]*\s)?(?:create|new)\b/

/** Tells whether a tool call files a bug report, and what it is about. */
export function reports(tools = REPORT_TOOLS): (tool: string, input: unknown) => { title: string } | undefined {
  const names = tools.map((p) => new RegExp(`^${p.replace(/[.+?^${}()|[\]\\]/g, "\\$&").replaceAll("*", ".*")}$`, "i"))
  return (tool, input) => {
    const fields = (input ?? {}) as Record<string, unknown>
    const text = (v: unknown) => (typeof v === "string" ? v : "")
    const command = text(fields.command) || text(fields.cmd)
    if (command) {
      if (!REPORT_COMMAND.test(command)) return
      const m = /\s(?:--title|--summary|-t|-s)[= ]\s*(?:"((?:[^"\\]|\\.)*)"|'([^']*)'|(\S+))/.exec(command)
      return { title: m?.[1] ?? m?.[2] ?? m?.[3] ?? "" }
    }
    if (!names.some((p) => p.test(tool))) return
    const nested = (fields.fields ?? fields.issue ?? {}) as Record<string, unknown>
    return { title: text(fields.title) || text(fields.summary) || text(fields.name) || text(nested.summary) || text(nested.title) }
  }
}
