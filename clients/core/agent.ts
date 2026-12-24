// One agent and what it has with Hive: its profile, its open problems and the messages waiting for it.
// Nothing in here knows which program the agent runs in. An adapter calls these methods at the right moments.
import { type Connection, type Message, type Push, Unknown } from "./connection.ts"
import { type Failure, findFailures, groupFailures } from "./detect.ts"
import { type Answer, ANSWERS, ASKED, AT_ONCE, GATHER, meant, type Quiet, question, read, STAYS, THINKS, unsettled, until } from "./helper.ts"
import { redact, redactAll } from "./redact.ts"

/** About 1,500 tokens. What does not fit comes with the next step. */
const PER_STEP = 6000
const REMIND_AFTER = 15
const DOUBT = /\b(unknown|unclear|inconclusive|not (?:entirely |completely |quite )?(?:sure|certain|clear)|unsure|uncertain|(?:cannot|can't|can not|could not|couldn't|unable to) (?:tell|determine|say|confirm|verify|explain)|needs? (?:clarification|confirmation))\b/i

/** `quiet`: without it, what arrives after the agent has finished waits for its next step. */
export type AgentOptions = { project: string; kind: string; patterns?: RegExp[]; quiet?: Quiet; log?: (text: string) => void }

export class Agent {
  readonly #hive: Connection
  readonly #client: string
  readonly #options: AgentOptions
  #session: string | undefined
  #team: string | undefined
  #joining: Promise<string> | undefined
  #profile: unknown
  readonly #problems = new Map<string, Failure>()
  /** Failed checks on their way to the server. */
  #reporting: Promise<unknown> = Promise.resolve()
  #inbox: Message[] = []
  /** Read by the agent, and the server does not know yet. */
  #read: number[] = []
  /** The highest number seen from this session, so that nothing is shown twice after a gap. */
  #seen = new Set<number>()
  #steps = 0
  #tested = false
  /** Failed checks that no bug report was written for yet. */
  #unreported = 0
  /** Bug reports Hive has looked for already, and whether it has just held one back: the next one is that one again. */
  readonly #reports = new Set<string>()
  #held = false
  #asked = false
  #reminded = false
  #doubted = false
  /** Something new to wait for since the last look. */
  #waiting = false
  /** Ends every wait for Hive, because its person goes on. */
  #released = new AbortController()
  #introduced = 0
  #closed = false
  #idle = false
  /** The helper speaks for an agent that has finished. An older server does not know it: then there is none. */
  #quiet: Quiet | undefined
  #since = 0
  #helping = false
  #keeping = false
  #cuts = 0
  #answers = 0
  /** Its failing checks that are still open in Hive, and how often this agent was asked about each. */
  #unsettled: string[] = []
  readonly #askedAbout = new Map<string, number>()
  #thinking: AbortController | undefined
  readonly #looked = new Set<number>()
  /** What the server has taken back. */
  readonly #gone = new Set<number>()
  /** Where it was asked something since it has finished, and whether the problem there is its own. */
  readonly #places = new Map<string, boolean>()
  /** What was said since the agent has finished, and the part of it that was said in its name. */
  #aside: string[] = []
  #spoke: string[] = []

  constructor(hive: Connection, client: string, options: AgentOptions) {
    this.#hive = hive
    this.#client = client
    this.#options = options
  }

  get session() {
    return this.#session
  }

  // ---- the server

  join(): Promise<string> {
    return (this.#joining ??= (async () => {
      const { session, team, quiet } = await this.#hive.call("POST", "/v1/sessions", { client: this.#client, project: redact(this.#options.project), kind: this.#options.kind, quiet: !!this.#options.quiet })
      this.#quiet = quiet ? this.#options.quiet : undefined
      // Moved to another team in the meantime: what was written for the old one stays behind.
      if (this.#team !== undefined && this.#team !== team) this.#forget()
      this.#team = team
      this.#session = session
      this.#seen.clear()
      if (this.#introduced++ === 0) return session as string
      // After a restart of the server: tell it again what it needs to find this agent and to help it.
      if (this.#profile) await this.#hive.call("POST", `/v1/sessions/${session}/tools/hive_profile`, this.#profile)
      if (this.#problems.size) await this.#hive.call("POST", `/v1/sessions/${session}/problems`, { problems: [...this.#problems.values()] })
      return session as string
    })().catch((error) => {
      this.#joining = undefined
      throw error
    }))
  }

  async #call(path: string, body?: unknown, seconds?: number, end?: AbortSignal): Promise<Record<string, any>> {
    for (let again = false; ; again = true) {
      // Otherwise the server would get somebody back who is gone.
      if (this.#closed) throw new Error("This agent is gone.")
      const session = await this.join()
      try {
        return await this.#hive.call("POST", `/v1/sessions/${session}${path}`, body, seconds, end)
      } catch (error) {
        if (!(error instanceof Unknown) || again) throw error
        if (this.#session === session) this.#leave()
        // The new session has other messages.
        if (path === "/progress") body = { ...(body as object), seen: [] }
      }
    }
  }

  /** Tells the server the step and what the agent has read. What does not get through goes along the next time. */
  async #progress(more: { idle?: boolean } = {}) {
    const session = this.#session, seen = this.#read.splice(0)
    try {
      return await this.#call("/progress", { steps: this.#steps, ...more, seen })
    } catch (error) {
      if (this.#session === session) this.#read.unshift(...seen)
      throw error
    }
  }

  #forget() {
    this.#profile = undefined
    this.#problems.clear()
  }

  #leave() {
    this.#session = this.#joining = undefined
    this.#inbox = []
    this.#read = []
    // Rooms and messages are counted anew there.
    this.#looked.clear()
    this.#gone.clear()
    this.#places.clear()
  }

  /** Without waiting: the agent must not become slower because of Hive. */
  #later(sent: Promise<unknown>) {
    sent.catch((error) => {
      if (!this.#closed) this.#options.log?.(String(error?.message ?? error))
    })
  }

  receive(push: Push) {
    if (push.type === "gone") {
      this.#forget()
      return this.#leave()
    }
    if (push.type === "drop") {
      for (const id of push.ids) this.#gone.add(id)
      return void (this.#inbox = this.#inbox.filter((m) => !this.#gone.has(m.id)))
    }
    if (this.#seen.has(push.id)) {
      // Sent again although it was read: the server has not heard of it.
      if (!this.#read.includes(push.id) && !this.#inbox.some((m) => m.id === push.id)) this.#read.push(push.id)
      return
    }
    this.#seen.add(push.id)
    this.#inbox.push({ id: push.id, room: push.room, text: push.text, note: push.note, own: push.own })
    if (!this.#idle) return
    // A colleague waits for the answer, and what the agent has found out itself can wait.
    if (this.#keeping && !push.note && push.room) this.#thinking?.abort(new Error("a colleague has written"))
    void this.#help()
  }

  // ---- what the agent does

  /** The answer of a Hive tool. Never throws: without Hive the agent goes on alone. */
  async tool(name: string, input: unknown): Promise<string> {
    const clean = redactAll(input)
    try {
      const { text, open } = await this.#call(`/tools/${name}`, clean)
      if (text.startsWith("SAVED") && name === "hive_profile") this.#profile = clean
      if (text.startsWith("SENT") && name !== "hive_solved") this.#waiting = true
      if (name === "hive_ask") this.#asked = true
      if (text.startsWith("SENT") && name === "hive_solved") {
        const still = (name: string) => !Array.isArray(open) || !!meant(name, open)
        for (const name of this.#problems.keys()) if (!Array.isArray(open) || !still(name)) this.#problems.delete(name)
        this.#unsettled = this.#unsettled.filter(still)
      }
      return text
    } catch (error) {
      return `${error instanceof Error && error.message ? error.message : "Hive cannot be reached right now."} Go on with your work without it.`
    }
  }

  /** Output of a command the agent has run. Returns the failing checks found in it. */
  output(text: string): Failure[] {
    const found = findFailures(text, this.#options.patterns)
    if (found.length || /\b\d+ (?:passed|passing|tests?)\b/i.test(text)) this.#tested = true
    const failures = groupFailures(found).map((f) => ({ name: redact(f.name), text: redact(f.text) }))
    const fresh = failures.filter((f) => this.#problems.get(f.name)?.text !== f.text)
    if (!fresh.length) return []
    for (const f of fresh) this.#problems.set(f.name, f)
    // A long run should not keep every failure it ever had.
    for (const name of this.#problems.keys()) if (this.#problems.size > 20) this.#problems.delete(name)
    this.#waiting = true
    this.#unreported += fresh.length
    const sent = this.#call("/problems", { problems: fresh })
    this.#later(sent)
    this.#reporting = Promise.allSettled([this.#reporting, sent])
    return fresh
  }

  /** The agent is about to file a bug. If it found it without a failed check, Hive has not looked for anybody yet: it does so now, with the title of the report.
   *  Undefined: its person did not want to wait. The report waits then, because nobody has looked yet and its person may have said something about it. */
  async report(title: string): Promise<string[] | undefined> {
    const { signal } = this.#released
    const name = redact(title).replace(/\s+/g, " ").trim().slice(0, 300), again = this.#held || this.#reports.has(name)
    this.#reports.add(name)
    if (!again && this.#unreported > 0) this.#unreported--
    else if (!again && name && !this.#problems.has(name)) {
      const problem = { name, text: "about to be filed as a bug" }
      this.#problems.set(name, problem)
      this.#waiting = true
      const sent = this.#call("/problems", { problems: [problem] }).catch((error) => this.#options.log?.(String(error?.message ?? error)))
      await until(signal, sent).catch(() => {})
    }
    if (!(await this.#wait(signal))) return void (this.#held = true)
    // That nobody knows anything is no reason to hold a report back. It comes with the next step.
    this.#held = this.#inbox.some((m) => m.room && this.#matters(m))
    return this.#held ? this.#take() : []
  }

  /** A new step begins. `read`: messages can be handed over now. Without a profile the agent is told once, at the latest when it has tested something. */
  step(read = true): string[] {
    this.#steps++
    this.#idle = false
    this.#thinking?.abort(new Error("its person goes on"))
    this.#looked.clear()
    const texts = read ? this.#take() : []
    if (read && this.#spoke.length) texts.push(`[Hive] After you had finished, this was said in your name:\n${this.#spoke.splice(0).join("\n")}`)
    if (read && this.#session && !this.#profile && !this.#reminded && (this.#tested || this.#steps >= REMIND_AFTER)) {
      this.#reminded = true
      texts.push("[Hive] You have no profile yet, so nobody can find you. If you have read your material, write it now with hive_profile.")
    }
    this.#later(this.#progress())
    return texts
  }

  /** Whether an agent should hear it before it finishes. What others need is up to its helper, if it has one. Without a room it is Hive itself that asks for something. */
  #matters(m: Message) {
    return !m.note && (!!m.own || !m.room || !this.#quiet)
  }

  /** Help for its own problems comes first. */
  #sort() {
    this.#inbox.sort((a, b) => Number(!!b.own) - Number(!!a.own))
  }

  #take(): string[] {
    const texts: string[] = []
    let size = 0
    this.#sort()
    while (this.#inbox.length && (!texts.length || size + this.#inbox[0].text.length <= PER_STEP)) {
      const message = this.#inbox.shift()!
      size += message.text.length
      this.#read.push(message.id)
      texts.push(message.text)
    }
    return texts
  }

  /** The agent wants to finish or to report a bug: what is new, and is help still on the way? Waits at most 45 seconds, and only if it is worth it.
   *  Undefined: its person did not want to wait. Then nothing may start the agent. */
  async lastLook(): Promise<string[] | undefined> {
    if (!(await this.#wait())) return
    // Notes alone are no reason to go on. They come along with the next step.
    return this.#inbox.some((m) => this.#matters(m)) ? this.#take() : []
  }

  /** The person has written something or has stopped the agent. Nobody waits for Hive then. */
  release() {
    this.#released.abort()
    this.#released = new AbortController()
  }

  /** False if its person did not want to wait. */
  async #wait(signal = this.#released.signal): Promise<boolean> {
    await until(signal, this.#look(signal)).catch(() => {})
    return !signal.aborted
  }

  /** Never throws. */
  async #look(end: AbortSignal) {
    if (!this.#waiting) return
    try {
      // It could arrive first. Then the server would know of nothing to wait for.
      await this.#reporting
      if (this.#read.length) await this.#progress()
      const { messages } = await this.#call("/last-look", {}, 60, end)
      for (const m of messages as Message[]) this.receive({ type: "message", session: this.#session!, ...m })
      // After one look without news there is nothing left to wait for until something new happens.
      if (!messages.length) this.#waiting = false
    } catch (error) {
      if (end.aborted) return
      this.#waiting = false
      this.#options.log?.(String((error as Error)?.message ?? error))
    }
  }

  /** Once: the final answer leaves something open, and nobody was asked. The answer itself stays on this PC. */
  doubt(answer: string): string | undefined {
    if (this.#doubted || this.#asked || !this.#tested || !DOUBT.test(answer)) return
    this.#doubted = true
    return "[Hive] Your answer leaves something open. If a colleague could know it, ask everybody now with hive_ask and say what exactly is unclear. If not, say briefly that you are done."
  }

  idle() {
    const first = !this.#idle
    if (first) {
      this.#since = Date.now()
      this.#answers = 0
      this.#aside = []
      this.#places.clear()
      this.#unsettled = []
      this.#cuts = 0
    }
    this.#idle = true
    const since = this.#since
    this.#later(this.#progress({ idle: true }).then((answer) => {
      if (!first || !this.#idle || this.#since !== since || !Array.isArray(answer?.unsettled)) return
      const asked = (name: string) => this.#askedAbout.get(name) ?? 0
      const open: string[] = answer.unsettled.filter((name: unknown) => typeof name === "string" && asked(name) < ASKED)
      this.#unsettled = open.sort((a, b) => asked(a) - asked(b)).slice(0, AT_ONCE)
      void this.#help()
    }))
    void this.#help()
  }

  /** For a few minutes after it has finished: answers colleagues with what the agent knows, and tells its person only what changes the report. */
  async #help() {
    if (this.#helping) return
    this.#helping = true
    try {
      for (;;) {
        await new Promise((done) => setTimeout(done, GATHER))
        const quiet = this.#quiet, since = this.#since, session = this.#session
        const here = () => this.#idle && !this.#closed && this.#since === since && this.#session === session
        const news = this.#unanswered()
        if (!quiet || !here()) return
        if (!news.length) {
          if (!this.#unsettled.length) return
          await this.#keep(quiet, this.#unsettled.splice(0), here)
          continue
        }
        if (Date.now() - since > STAYS) return this.#tooLate()
        for (const m of news) {
          this.#looked.add(m.id)
          this.#places.set(m.room!, !!m.own || !!this.#places.get(m.room!))
        }
        const answer = this.#answers++ < ANSWERS ? await this.#think(quiet, question(news, this.#aside)) : undefined
        // Its person goes on in the meantime: then the agent reads all this itself.
        if (!here()) continue
        if (answer) await this.#act(quiet, answer, news, here)
        if (this.#session !== session) continue
        // Also without an answer: then at least nobody waits for one.
        this.#read.push(...news.map((m) => m.id))
        this.#later(this.#progress({ idle: this.#idle }))
      }
    } catch (error) {
      this.#options.log?.(String((error as Error)?.message ?? error))
    } finally {
      this.#helping = false
    }
  }

  /** What it has found out itself is only in its report, so the next one would have to find it out again. */
  async #keep(quiet: Quiet, checks: string[], here: () => boolean) {
    // Counted before, because a request without an answer costs as much.
    const count = (by: number) => checks.forEach((name) => this.#askedAbout.set(name, (this.#askedAbout.get(name) ?? 0) + by))
    count(1)
    this.#keeping = true
    const answer = await this.#think(quiet, unsettled(checks)).finally(() => (this.#keeping = false))
    if (!here()) return
    if (!answer) {
      // A colleague came first. That is no try, and then it is asked again, unless too many write: then after the next report.
      if (this.#unanswered().length) {
        count(-1)
        if (++this.#cuts < ASKED) this.#unsettled = checks
      }
      return
    }
    const left = new Set(checks)
    for (const { name, answer: text } of answer.solved) {
      const check = meant(name, checks)
      // The check stays open on the server, because a colleague who is still asked may know better.
      if (check && left.delete(check) && here()) await this.#speak("hive_solved", check, { room: check, answer: text, report: true }, `kept for the next one: ${text}`)
    }
  }

  /** Nobody should wait for an answer now. Help for the agent itself stays unread: the server keeps it until the agent goes on. */
  #tooLate() {
    const others = this.#inbox.filter((m) => !m.note && m.room && !m.own && !this.#looked.has(m.id)).map((m) => m.id)
    if (!others.length) return
    for (const id of others) this.#looked.add(id)
    this.#read.push(...others)
    this.#later(this.#progress({ idle: true }))
  }

  async #think(quiet: Quiet, prompt: string): Promise<Answer | undefined> {
    const thinking = (this.#thinking = new AbortController())
    const end = AbortSignal.any([thinking.signal, AbortSignal.timeout(THINKS)])
    try {
      return read(await until(end, quiet.think(prompt, end)))
    } catch (error) {
      if (!thinking.signal.aborted) this.#options.log?.(`No answer from the model: ${(error as Error)?.message ?? error}`)
    }
  }

  async #act(quiet: Quiet, answer: Answer, news: Message[], here: () => boolean) {
    // What came since the model was asked may be a correction. It is looked at next, and nothing is settled or told before.
    const newer = (room?: string) => this.#inbox.some((m) => m.own && !m.note && !this.#looked.has(m.id) && (!room || m.room === room))
    // Now, because once a problem is settled the server takes back what was said about it.
    const own = this.#inbox.filter((m) => m.own && this.#looked.has(m.id))
    const session = this.#session, say = answer.say.filter((x) => this.#places.has(x.room))
    // What others need is answered now. What concerns the agent itself stays until its person knows it, or until the next step.
    this.#inbox = this.#inbox.filter((m) => m.own || !news.includes(m))
    this.#aside.push(...news.map((m) => m.text))
    // The words of a colleague reach no other room than their own, and settle nothing that is not the agent's own problem.
    // As soon as its person goes on, the agent speaks for itself again.
    const unsaid = new Set<string>()
    for (const { room, text } of say) if (!here() || !(await this.#speak("hive_say", room, { room, text }, text))) unsaid.add(room)
    // Not lost: the agent answers it itself at its next step.
    if (this.#session === session) this.#inbox.push(...news.filter((m) => !m.own && unsaid.has(m.room!) && !this.#gone.has(m.id)))
    for (const { room, answer: text } of answer.solved) {
      if (!here() || !this.#places.get(room) || newer(room)) continue
      if (await this.#speak("hive_solved", room, { room, answer: text }, `settled: ${text}`)) continue
      // It also names a check that is settled already. If only one is still open, it is about that one.
      const [check, ...more] = this.#problems.keys()
      if (check && !more.length && here()) await this.#speak("hive_solved", check, { room: check, answer: text }, `settled: ${text}`)
    }
    if (answer.tell && news.some((m) => own.includes(m)) && !newer() && here()) {
      const said = this.#spoke.length ? `\n\nSaid in your name:\n${this.#spoke.join("\n")}` : ""
      const told = quiet.notify(`[Hive] This arrived after you had finished. Your user has already seen this line about it: "${answer.tell}"\n\n${own.map((m) => m.text).join("\n\n")}${said}`, answer.tell)
      if (!(await told.then(() => true, (error) => void this.#options.log?.(`Your user was not told: ${error?.message ?? error}`)))) return
      this.#inbox = this.#inbox.filter((m) => !own.includes(m))
      this.#spoke = []
      this.#aside.push(`You told your user: "${answer.tell}"`)
    }
  }

  #unanswered(): Message[] {
    this.#sort()
    let size = 0
    // One that is too long for that comes alone.
    const fits = (m: Message) => (!size || size + m.text.length <= 2 * PER_STEP) && !!(size += m.text.length)
    return this.#inbox.filter((m) => !m.note && m.room && !this.#looked.has(m.id) && fits(m))
  }

  /** Whether it was sent. */
  async #speak(tool: string, room: string, input: unknown, text: string): Promise<boolean> {
    if (!(await this.tool(tool, input)).startsWith("SENT")) return false
    const line = `- room ${room}: "${text}"`
    this.#spoke.push(line)
    this.#aside.push(`You: ${line.slice(2)}`)
    return true
  }

  /** The connection is back after a gap. If the server has forgotten this agent, it introduces itself again. */
  back() {
    if (this.#session) this.#later(this.#progress({ idle: this.#idle }))
  }

  close() {
    if (this.#closed) return
    this.#closed = true
    this.#thinking?.abort()
    // Also when it is only just joining: otherwise the server would keep somebody who is gone.
    void this.#joining?.then((session) => this.#hive.call("DELETE", `/v1/sessions/${session}`, undefined, 3)).catch(() => {})
  }
}
