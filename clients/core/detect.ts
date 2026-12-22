// Finds failing tests in the output of a shell command. Only the test's name and its error message ever leave the PC,
// so every parser starts from a format that is unmistakable and reads nothing but the failure block itself.

export type Failure = { name: string; text: string }

// `at` is the offset in the output, `key` tells two tests with the same name apart
type Hit = Failure & { at: number; key?: string }
type Line = { s: string; at: number }

const MAX_INPUT = 2 * 1024 * 1024
const MAX_LINE = 4000
const MAX_BLOCK = 80
const MAX_TEXT = 400

const ANSI = /\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[=>@-Z\\-_])/g
const STACK = /^\s*at .*(?::\d+:\d+\)?|:\d+\)|\(<anonymous>\)|\(native\))$/
const CODE_FRAME = /^\s*(?:>\s*)?(?:\d+\s*)?\|/

const WINDOWS_PATH = /(?<![A-Za-z])(?:file:\/{2,3})?[A-Za-z]:[\\/]+(?:[^\\/:*?"<>|'\n]{1,80}[\\/]+)*[^\\/:*?"<>|'\s()]*(?::\d+)*/g
// absolute paths are told from the paths of a URL by their first folder
const UNIX_ROOTS = "home|Users|tmp|var|opt|usr|root|srv|mnt|private|builds|workspace|github|runner|__w"
const UNIX_PATH = new RegExp(`(?<![\\w.:/-])(?:file://)?/(?:${UNIX_ROOTS})/(?:[^/:'"\\n()]{1,80}/)*[^/\\s:'"()]*(?::\\d+)*`, "g")
const SOURCE_PATH =
  /(?<![\w\\/.-])(?:\.{1,2}[\\/])?(?:[\w.-]+[\\/])+[\w.-]+\.(?:[cm]?[jt]sx?|py|java|kt|cs|go|rb|robot|feature|json)\b(?::\d+)*/g

function message(parts: string[]): string {
  const text = parts.join(" ").slice(0, MAX_LINE)
  return text
    .replace(WINDOWS_PATH, "<file>")
    .replace(UNIX_PATH, "<file>")
    .replace(SOURCE_PATH, "<file>")
    .replace(/\s+/g, " ")
    .replaceAll(" (<file>)", "")
    .trim()
    .slice(0, MAX_TEXT)
}

/** The lines after `from` up to the first one that `ends` the block. */
function block(lines: Line[], from: number, ends: (s: string) => boolean): string[] {
  const out: string[] = []
  for (let i = from; i < lines.length && i < from + MAX_BLOCK && !ends(lines[i].s); i++) out.push(lines[i].s)
  return out
}

/** Playwright Test, list and line reporter: numbered blocks `  1) [project] › file:3:3 › describe › title ───`. */
function playwright(lines: Line[]): Hit[] {
  const header = /^ {2}\d+\) (?:\[[^\]]*\] › )?[^›]*?\.(?:[cm]?[jt]sx?|feature):\d+:\d+ › (.*)$/
  const flaky = new Set<string>()
  const hits: Hit[] = []
  let inFlaky = false
  const title = (s: string) => s.replace(/(?<![ ─])[ ─]+$/, "").split(" › ").join(" > ")
  for (let i = 0; i < lines.length; i++) {
    const s = lines[i].s
    // a test that passed on a retry is listed under "N flaky": it did not fail
    if (/^ {2}\d+ [a-z]/.test(s)) inFlaky = /^ {2}\d+ flaky$/.test(s)
    else if (inFlaky) {
      const listed = /^ {4}(?:\[[^\]]*\] › )?[^›]*?:\d+:\d+ › (.*)$/.exec(s)
      if (listed) flaky.add(title(listed[1]))
    }
    const m = header.exec(s)
    if (!m) continue
    const body: string[] = []
    let callLog = false
    for (const line of block(lines, i + 1, (l) => /^ {0,3}\S|^\s+(?:Retry #\d|Error Context:|attachment #)/.test(l))) {
      if (/^\s*Call log:/.test(line)) callLog = true
      else if (callLog) callLog = line.trim() !== ""
      else if (!STACK.test(line) && !CODE_FRAME.test(line) && !/^\s*[-+] (?:Expected|Received)\s+[-+] \d+/.test(line)) body.push(line)
    }
    hits.push({ name: title(m[1]), text: message(body), at: lines[i].at })
  }
  return hits.filter((hit) => !flaky.has(hit.name))
}

/** Vitest: ` FAIL  file > describe > title`. Tests with an identical error share one block below several headers. */
function vitest(lines: Line[]): Hit[] {
  const header = /^ FAIL {2}(?:\|[^|]*\| )?\S+\.(?:[cm]?[jt]sx?|vue|svelte) > (.*)$/
  const retry = / \((?:initial run|\d+(?:st|nd|rd|th) (?:retry|repeat))\)$/
  const found = new Map<string, Hit>()
  let waiting: { name: string; retried: boolean; at: number }[] = []
  for (let i = 0; i < lines.length; i++) {
    const m = header.exec(lines[i].s)
    if (!m) continue
    waiting.push({ name: m[1].replace(retry, "").split(" > ").join(" > "), retried: retry.test(m[1]), at: lines[i].at })
    if (header.test(lines[i + 1]?.s ?? "")) continue
    const body = block(lines, i + 1, (l) => /^ ❯ |^⎯|^ FAIL /.test(l) || STACK.test(l) || CODE_FRAME.test(l))
    const text = message(body.filter((l) => !/^[-+] (?:Expected|Received)\b/.test(l)))
    for (const { name, retried, at } of waiting) {
      const before = found.get(name)
      if (!before) found.set(name, { name, text, at })
      // soft assertions: one header per failed assertion
      else if (!retried && !before.text.includes(text)) before.text = message([before.text, text])
    }
    waiting = []
  }
  return [...found.values()]
}

/** Jest: `  ● describe › title`. */
function jest(lines: Line[]): Hit[] {
  if (!lines.some((l) => /^(?:Tests|Test Suites): +\d|^ ?(?:FAIL|PASS) +\S.*\.[cm]?[jt]sx?\b/.test(l.s))) return []
  const hits: Hit[] = []
  for (let i = 0; i < lines.length; i++) {
    const m = /^ {2}● (.+)$/.exec(lines[i].s)
    if (!m || /^(?:Console$|Test suite failed|.*Warning)/.test(m[1])) continue
    const body = block(lines, i + 1, (l) => /^ {0,3}\S|^\s+Cause:$/.test(l) || STACK.test(l) || CODE_FRAME.test(l))
    const text = message(body.filter((l) => !/^\s*[-+] (?:Expected|Received)\s+[-+] \d+|^\s*at \S+ \(/.test(l)))
    hits.push({ name: m[1].split(" › ").join(" > "), text, at: lines[i].at })
  }
  return hits
}

/** Mocha and Cypress: after "N failing", `  1) describe` / `       title:` / message / stack. */
function mocha(lines: Line[]): Hit[] {
  const hits: Hit[] = []
  let failing = false
  for (let i = 0; i < lines.length; i++) {
    if (/^ +\d+ failing$/.test(lines[i].s)) failing = true
    const m = failing ? /^ {2}\d+\) (.+)$/.exec(lines[i].s) : null
    if (!m) continue
    const titles = [m[1].trim()]
    let j = i + 1
    while (!titles.at(-1)!.endsWith(":") && titles.length < 10 && /^ {5,}\S/.test(lines[j]?.s ?? "")) titles.push(lines[j++].s.trim())
    if (!titles.at(-1)!.endsWith(":")) continue
    const body = block(lines, j, (l) => STACK.test(l) || /^ {2}(?:\d+\) |\(\w)|^npm (?:ERR!|error)/.test(l))
    hits.push({ name: titles.join(" > ").slice(0, -1), text: assertion(body), at: lines[i].at })
  }
  return hits
}

/** Mocha and Cucumber add a "+ expected - actual" diff: it is only needed when the message does not show the values itself. */
function assertion(body: string[]): string {
  const cut = body.findIndex((l) => l.trim() === "+ expected - actual")
  if (cut < 0) return message(body)
  const head = body.slice(0, cut)
  if (head.some((l) => /!==|==|expected .* (?:to|got|but)/.test(l))) return message(head)
  // without the colours, Node's inline "actual expected" line reads as a wrong value: the diff below has both
  const inline = head.findIndex((l) => l.trim() === "actual expected")
  return message([...(inline < 0 ? head : head.slice(0, inline)), "(- actual + expected)", ...body.slice(cut + 1)])
}

/** Cucumber-JS: `1) Scenario: title # features/x.feature:3`, the steps, then the error of the failed one. */
function cucumber(lines: Line[]): Hit[] {
  const header = /^\s*\d+\) (?:Scenario(?: Outline)?: )?(.*?) # (\S[^#]*\.feature:\d+)$/
  const step = /^\s*(?:[✔✖✓✗×?-] )?(?:Given|When|Then|And|But|Before|After)\b.* # |^\s*[✔✖✓✗×-] (?:Before|After)\b/
  const hits: Hit[] = []
  for (let i = 0; i < lines.length; i++) {
    const m = header.exec(lines[i].s)
    if (!m) continue
    const body = block(lines, i + 1, (l) => header.test(l) || STACK.test(l) || /^\d+ scenarios? \(/.test(l))
    const text = assertion(body.filter((l) => !step.test(l)))
    hits.push({ name: m[1], text, at: lines[i].at, key: `${m[1]} ${m[2]}` })
  }
  return hits
}

/** pytest: `___ Class.test ___` blocks with `E   ` lines, and the `FAILED file.py::Class::test - message` summary. */
function pytest(lines: Line[]): Hit[] {
  const found = new Map<string, Hit>()
  // "Class.test[1.5]" and "Class::test[1.5]" are the same test: only the part before the parameters is split
  const title = (s: string, separator: string) => {
    const open = s.indexOf("[")
    const head = open < 0 ? s : s.slice(0, open)
    return head.split(separator).join(" > ") + (open < 0 ? "" : s.slice(open))
  }
  const sectioned = lines.some((l) => /^=+ (?:FAILURES|ERRORS) =+$/.test(l.s))
  const boundary = /^(?:_{3,} .* _{3,}|=+ .* =+)$/
  for (let i = 0; i < lines.length; i++) {
    const s = lines[i].s
    const head = sectioned ? /^_{3,} (?:ERROR at (?:setup|teardown) of )?(\S.*?) _{3,}$/.exec(s) : null
    if (head) {
      const body: string[] = []
      for (let j = i + 1; j < lines.length && !boundary.test(lines[j].s); j++) {
        const e = /^E(?: {1,}|$)(.*)$/.exec(lines[j].s)
        if (e && body.length < MAX_BLOCK && !/^\s*(?:\?|Use -v|Omitting |Full diff:)/.test(e[1])) body.push(e[1])
      }
      const name = title(head[1], ".")
      if (body.length && !found.has(name)) found.set(name, { name, text: message(body), at: lines[i].at })
      continue
    }
    const summary = /^(?:FAILED|ERROR) [^ :]+\.py::(.*)$/.exec(s)
    if (!summary) continue
    const dash = summary[1].indexOf(" - ")
    const name = title(dash < 0 ? summary[1] : summary[1].slice(0, dash), "::")
    if (!found.has(name)) found.set(name, { name, text: message([dash < 0 ? "" : summary[1].slice(dash + 3)]), at: lines[i].at })
  }
  return [...found.values()]
}

/** Python unittest: `===` / `FAIL: test_x (module.Class.test_x)` / `---` / traceback / message. */
function unittest(lines: Line[]): Hit[] {
  const hits: Hit[] = []
  const end = /^(?:={50,}|-{50,}|Stdout:|Stderr:|Ran \d+ tests? in .*)$/
  for (let i = 1; i < lines.length; i++) {
    const m = /^(?:FAIL|ERROR): (\w+) \(([\w.<>]+)\)(.*)$/.exec(lines[i].s)
    if (!m || !/^={50,}$/.test(lines[i - 1].s)) continue
    let j = i + 1
    while (j < lines.length && j < i + 10 && !/^-{50,}$/.test(lines[j].s)) j++
    const body = block(lines, j + 1, (l) => end.test(l))
    // the message follows the last traceback: its first line that is not indented
    let start = body.findLastIndex((l) => l.startsWith("Traceback "))
    if (start < 0) continue
    do start++
    while (start < body.length && /^\s|^$/.test(body[start]))
    const path = m[2].split(".")
    if (path.at(-1) === m[1]) path.pop()
    const name = `${path.at(-1)} > ${m[1]}${m[3]}`
    hits.push({ name, text: message(body.slice(start).filter((l) => !l.startsWith("?"))), at: lines[i].at })
  }
  return hits
}

/** Java: a wrapped exception names the real reason in its last `Caused by:`, below the stack trace. */
function withCause(body: string[], lines: Line[], from: number, ends: (s: string) => boolean): string {
  const text = message(body)
  let last = -1
  for (let i = from; i < lines.length && i < from + 300 && !ends(lines[i].s); i++) if (/^\s*Caused by:/.test(lines[i].s)) last = i
  if (last < 0) return text
  const found = block(lines, last, (l) => l.trim() === "" || /^\s+(?:at |\.\.\. \d+ )/.test(l) || ends(l))
  const cause = message(found.map((l) => l.replace(/^\s*Caused by:/, "").replace(JAVA_SOURCE, ""))).slice(0, 200)
  return cause && !text.includes(cause) ? `${text.slice(0, MAX_TEXT - cause.length - 13)} (caused by ${cause})` : text
}

const JAVA_SOURCE = / at [\w$]+\.(?:java|kt|groovy):\d+$/

/** Maven Surefire: `[ERROR] a.b.Class.method -- Time elapsed: 1 s <<< FAILURE!`, before 3.x `method(a.b.Class)`. */
function surefire(lines: Line[]): Hit[] {
  const hits: Hit[] = []
  for (let i = 0; i < lines.length; i++) {
    if (!lines[i].s.endsWith("!")) continue
    const m = /^(?:\[ERROR\] )?(\S.*?)(?<! ) +(?:-- )?Time elapsed: [\d.,]+ s(?:ec)? +<<< (?:FAILURE|ERROR)!$/.exec(lines[i].s)
    if (!m || m[1].startsWith("Tests run:")) continue
    const old = /^([^()]+)\(([\w.$]+)\)$/.exec(m[1])
    const path = (old ? `${old[2]}.${old[1]}` : m[1].replace(/\([^)]*\)/, "")).split(".")
    // AssertJ starts its message with an empty line and "[description]", so neither ends the block
    const ends = (l: string) => /^\[(?:DEBUG|INFO|WARNING|ERROR)\]|^(?:Results ?:|Tests run:)|<<< (?:FAILURE|ERROR)!/.test(l)
    const body = block(lines, i + 1, (l) => ends(l) || STACK.test(l) || /^\s+at |^\s*(?:Caused by|Suppressed):/.test(l))
    hits.push({ name: path.slice(-2).join(" > ").replaceAll("$", " > "), text: withCause(body, lines, i + 1, ends), at: lines[i].at })
  }
  return hits
}

/** Gradle: `Class > method() FAILED` and an indented exception; by default without its message. */
function gradle(lines: Line[]): Hit[] {
  const hits: Hit[] = []
  for (let i = 0; i < lines.length; i++) {
    const s = lines[i].s
    if (!s.endsWith(" FAILED") || !s.includes(" > ") || /^[\s>]/.test(s)) continue
    if (!/^ {4}(?:[a-z][\w$]*\.)+[A-Z][\w$]*(?::| at |$)/.test(lines[i + 1]?.s ?? "")) continue
    // an empty line inside belongs to the message, or stands before "Caused by:" on a line of its own
    const ends = (l: string) => l !== "" && !l.startsWith("    ")
    const body = block(lines, i + 1, (l) => ends(l) || /^\s+(?:at |Caused by:)/.test(l))
    const text = withCause(body.map((l) => l.replace(JAVA_SOURCE, "")), lines, i + 1, ends)
    hits.push({ name: s.slice(0, -" FAILED".length).replace(/\(\)/g, ""), text, at: lines[i].at })
  }
  return hits
}

/** dotnet test: `  Failed Name [12 ms]`, `  Error Message:`, `  Stack Trace:`. */
function dotnet(lines: Line[]): Hit[] {
  const hits: Hit[] = []
  for (let i = 0; i < lines.length; i++) {
    const m = /^ {2}Failed (\S.*) \[[^\]]*\]$/.exec(lines[i].s)
    if (!m || lines[i + 1]?.s !== "  Error Message:") continue
    const open = m[1].indexOf("(")
    const path = (open < 0 ? m[1] : m[1].slice(0, open)).split(".")
    const name = path.slice(-2).join(" > ") + (open < 0 ? "" : m[1].slice(open))
    const body = block(lines, i + 2, (l) => /^ {2}(?:Stack Trace:|Standard |Failed |Passed )|^(?:Failed|Passed)!/.test(l))
    hits.push({ name, text: message(body), at: lines[i].at })
  }
  return hits
}

/** `go test -json`: the same lines as with -v, each in an event. Packages run side by side, so their lines are put together again. */
function goEvents(lines: Line[]): Line[] {
  const packages = new Map<string, Line[]>()
  for (const { s, at } of lines) {
    if (!s.startsWith('{"') || !s.includes('"Action":"output"')) continue
    try {
      const { Package = "", Output = "" } = JSON.parse(s)
      if (!packages.has(Package)) packages.set(Package, [])
      packages.get(Package)!.push({ s: String(Output).replace(/\n$/, ""), at })
    } catch {
      // cut off, or something else
    }
  }
  return [...packages.values()].flat()
}

/** Go: `--- FAIL: TestX/sub_case`; the log lines follow it, or with -v precede it below `=== RUN`. */
function golang(plain: Line[]): Hit[] {
  const events = goEvents(plain)
  const lines = events.length ? events : plain
  const log = /^\s+[\w.-]+\.go:\d+: ?(.*)$/
  const marker = /^\s*(?:=== [A-Z]+|--- (?:FAIL|PASS|SKIP):)|^(?:FAIL|PASS|ok)\b/
  const logs = new Map<string, string[]>()
  const failed: { test: string; body: string[]; at: number }[] = []
  let running = ""
  let target: string[] | undefined
  for (const { s, at } of lines) {
    const run = /^=== (?:RUN|CONT|NAME) +(\S+)$/.exec(s)
    const fail = /^\s*--- FAIL: (\S+) \([\d.]+s\)$/.exec(s)
    if (run) {
      running = run[1]
      if (!logs.has(running)) logs.set(running, [])
      target = logs.get(running)
    } else if (fail) {
      target = [...(logs.get(fail[1]) ?? [])]
      failed.push({ test: fail[1], body: target, at })
    } else if (marker.test(s) || /^goroutine \d+ /.test(s)) target = undefined
    else if (target && target.length < MAX_BLOCK) {
      const m = log.exec(s)
      if (m) target.push(m[1])
      else if (s.startsWith("panic: ") || (target.length && /^(?: {8}|\t)/.test(s))) target.push(s)
    }
  }
  // a parent without messages of its own only says that a subtest failed
  const parents = new Set<string>()
  for (const { test } of failed) {
    for (let slash = test.indexOf("/"); slash > 0; slash = test.indexOf("/", slash + 1)) parents.add(test.slice(0, slash))
  }
  return failed
    .filter((f) => f.body.length || !parents.has(f.test))
    .map(({ test, body, at }) => {
      const [top, ...subs] = test.split("/")
      const name = [top, ...subs.map((sub) => sub.replaceAll("_", " "))].join(" > ")
      // testify reports the source position and the test name among the values
      let trace = false
      const kept = body.filter((l) => {
        if (/^\s*Error Trace:/.test(l)) trace = true
        else if (/^\s*Error:/.test(l)) trace = false
        return !trace && !/^\s*Test:/.test(l)
      })
      return { name, text: message(kept), at }
    })
}

/** Robot Framework: `Test Name    | FAIL |` followed by the message and a line of dashes. */
function robot(lines: Line[]): Hit[] {
  if (!lines.some((l) => /^[=-]{70,}$/.test(l.s))) return []
  const hits: Hit[] = []
  for (let i = 0; i < lines.length; i++) {
    const s = lines[i].s.trimEnd()
    if (!s.endsWith(" | FAIL |")) continue
    const body = block(lines, i + 1, (l) => /^[=-]{70,}|\| (?:PASS|FAIL) \|\s*$/.test(l))
    // suites end with the same marker, followed by their totals
    if (body.some((l) => /^\d+ (?:critical )?tests?, \d+ /.test(l))) continue
    const name = s.slice(0, -" | FAIL |".length).split(" :: ")[0].trim()
    hits.push({ name, text: message(body), at: lines[i].at })
  }
  // --console dotted: `FAIL: Suite.Test Name` between two lines of dashes, only at the end
  for (let i = 1; i < lines.length; i++) {
    const m = /^FAIL: (.+)$/.exec(lines[i].s)
    if (!m || !/^-{70,}$/.test(lines[i - 1].s)) continue
    const body = block(lines, i + 1, (l) => /^[=-]{70,}$/.test(l))
    hits.push({ name: m[1].split(/\.(?=[^\d\s])/).at(-1)!, text: message(body), at: lines[i].at })
  }
  return hits
}

/** Hive's own format: `[qa-result] {"check": "...", "status": "FAIL", "observed": "..."}`. */
function qaResult(line: string, at: number): Hit | undefined {
  const marker = line.indexOf("[qa-result] ")
  if (marker < 0) return
  try {
    const result = JSON.parse(line.slice(marker + "[qa-result] ".length, line.lastIndexOf("}") + 1))
    if (typeof result?.check !== "string" || !result.check || !/^fail(?:ed)?$/i.test(String(result.status))) return
    const observed = result.observed ?? ""
    return { name: result.check, text: message([typeof observed === "string" ? observed : JSON.stringify(observed)]), at }
  } catch {
    // broken JSON, or source code that prints the marker
  }
}

const PARSERS = [playwright, vitest, jest, mocha, cucumber, pytest, unittest, surefire, gradle, dotnet, golang, robot]

/**
 * Every failing test in the output of one command, in order, without duplicates.
 * `extra`: user patterns with the named groups `name` and optionally `text`.
 */
export function findFailures(output: string, extra: RegExp[] = []): Failure[] {
  let raw = output
  if (raw.length > MAX_INPUT) {
    raw = raw.slice(-MAX_INPUT)
    raw = raw.slice(raw.indexOf("\n") + 1)
  }
  const clean = raw.replace(ANSI, "").replace(/\r\n?/g, "\n")

  const hits: Hit[] = []
  const lines: Line[] = []
  let at = 0
  for (const full of clean.split("\n")) {
    const own = qaResult(full, at)
    if (own) hits.push(own)
    lines.push({ s: full.length > MAX_LINE ? full.slice(0, MAX_LINE) : full, at })
    at += full.length + 1
  }
  for (const parse of PARSERS) hits.push(...parse(lines))
  for (const pattern of extra) {
    const flags = pattern.flags.includes("g") ? pattern.flags : `${pattern.flags}g`
    for (const m of clean.matchAll(new RegExp(pattern.source, flags))) {
      const name = m.groups?.name?.trim()
      if (name) hits.push({ name, text: message([m.groups?.text ?? ""]), at: m.index })
    }
  }

  const seen = new Set<string>()
  const failures: Failure[] = []
  for (const { name, text, key = name } of hits.sort((a, b) => a.at - b.at)) {
    if (seen.has(key)) continue
    seen.add(key)
    failures.push({ name, text })
  }
  return failures
}

/** The text without what differs between two occurrences of one problem. */
function cause(text: string): string {
  return text
    .replace(/\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi, "<id>")
    .replace(/\b\d{4}-\d{2}-\d{2}(?:[T ]\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:?\d{2})?)?/g, "<time>")
    .replace(/\b\d{1,2}:\d{2}(?::\d{2}(?:\.\d+)?)?\b/g, "<time>")
    // ids mix letters and digits: "0x1f4a", "cus_9fKs2a", "a3f9c1d"
    .replace(/\b[\w-]{5,}\b/g, (word) => (/\d/.test(word) && /[a-z]/i.test(word) ? "<id>" : word))
    // other values stay: "received 402" and "received 503" are two problems, and the values are what colleagues compare
    .replace(/\b\d{7,}\b/g, "<id>")
    .replace(/\b(order|user|customer|account|booking|request|item|product|ticket|invoice|port|line|id|no|nr)([ .:=#]+)\d+/gi, "$1$2<id>")
    .replace(/\b\d+ ?ms\b/g, "<time>")
}

/**
 * Failures with the same cause become one, so that a service that is down is one problem and not 200.
 * At most `limit` results; what is left over is counted in the last text.
 */
export function groupFailures(failures: Failure[], limit = 5): Failure[] {
  const groups = new Map<string, Failure[]>()
  for (const failure of failures) {
    // no message, or only the class of an exception: nothing says that two failures are the same problem
    const key = /^[\w.$]*(?: \(caused by [\w.$]+\))?$/.test(failure.text) ? `name ${failure.name}` : `text ${cause(failure.text)}`
    const group = groups.get(key)
    if (group) group.push(failure)
    else groups.set(key, [failure])
  }
  const all = [...groups.values()]
  const out = all.slice(0, limit).map((group) => {
    const [{ name, text }] = group
    if (group.length === 1) return { name, text }
    return { name: `${name} and ${group.length - 1} more`, text: `${text} (the same in ${group.length} tests)` }
  })
  const left = all.slice(limit).reduce((sum, group) => sum + group.length, 0)
  const last = out.at(-1)
  if (left && last) last.text += ` (${left} other failures not listed)`
  return out
}
