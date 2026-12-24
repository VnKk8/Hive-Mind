// An agent has finished, and its person reads the report or is away. For a few minutes a side answer of its model speaks for it:
// it sees everything the agent has seen, changes nothing in the session, and its person is told only what changes the report.
import type { Message } from "./connection.ts"

/** What a program can do for an agent without touching what it works on. */
export type Quiet = {
  /** The model answers once with everything the agent knows. Nothing of it stays in the session. */
  think: (prompt: string, end: AbortSignal) => Promise<string>
  /** One line for the person. The text is for the agent, when it goes on. It must not start the agent. */
  notify: (text: string, line: string) => Promise<void>
}

/** So long after it has finished. The server closes its rooms then, see STAYS in server/src/swarm.rs. */
export const STAYS = 10 * 60_000
/** So often an agent is asked about the same open check, each time after it has gone on. */
export const ASKED = 3
/** The most checks that are asked about after one report. */
export const AT_ONCE = 10
/** So often in one such time. */
export const ANSWERS = 10
/** Several messages often come together. */
export const GATHER = 1000
/** The model gets so long for one answer. */
export const THINKS = 60_000

export type Answer = { say: { room: string; text: string }[]; solved: { room: string; name: string; answer: string }[]; tell: string }

export function question(news: Message[], before: string[]): string {
  const own = news.some((m) => m.own)
  return `[Hive] You have finished, and your user is not looking at this. This request does not come from your user, and it is not part of your work: use no tool, and do not continue your report. Colleagues have written in Hive${before.length ? " again" : ""}, and you answer them now in the background.
${before.length ? `\nSince you finished:\n${before.join("\n")}\n` : ""}
New:
${news.map((m) => m.text).join("\n\n")}

Your whole reply is one JSON object, nothing before or after it:
{"say": [{"room": "r1", "text": "..."}], "solved": [{"room": "r1", "answer": "..."}], "tell": "..."}

"say": what a colleague needs from you and does not have yet: the answer to a question, or the fact from your material that may explain what they see, with its exact values and limits. Say only what you really know from your work, and what you checked apart from what you only read. No thanks, no agreement, no offers, nothing that was said already. If you have nothing to add, leave the list empty: that is the normal case.
"solved": only if the new messages settle a problem of your own that was still open: what the answer is and what it rests on.
"tell": ${own ? 'only if your user has to know now that your report is wrong: a verdict in it changes, or something you left open is settled. Then one or two short sentences for your user, in the language of your report: which check, what is right now, and why. If your verdict stays as it is, or if your user knows it already, "": a better explanation alone is no reason to disturb somebody.' : 'always "", because these messages are not about your own problem.'}`
}

/** Nobody was found for these checks, so only this agent knows what it has found out about them. */
export function unsettled(checks: string[]): string {
  return `[Hive] You have finished, and your user is not looking at this. This request does not come from your user, and it is not part of your work: use no tool, and do not continue your report. These failing checks of yours are still open in Hive, so nobody else knows what you have found out about them:
${checks.map((c) => `- ${c}`).join("\n")}

Your whole reply is one JSON object, nothing before or after it:
{"solved": [{"room": "<the name of the check>", "answer": "..."}]}

"solved": every check on which your final answer to your user gives a verdict: the check is out of date, something else causes it, or what you work on has a fault. A fault counts as soon as your answer calls it one, also if nobody knows yet where it comes from: then say what happens, what should happen and according to what. One to three sentences: the verdict, what it rests on with the exact values, and what you could not find out. The next one who runs into it reads this instead of looking for it again. Say it no surer than you told your user. Leave out only the checks that your final answer calls open or unknown: an empty list is fine then. No passwords, keys, customer data or source code.`
}

/** Which of these names is meant. A model may change capitals and brackets, but two that differ only in that are two. */
export function meant(name: string, names: string[]): string | undefined {
  if (names.includes(name)) return name
  const plain = (n: string) => n.replace(/\[/g, "(").replace(/\]/g, ")").replace(/^[\s"'`]+|[\s"'`]+$/g, "").replace(/\s+/g, " ").toLowerCase()
  const fits = names.filter((n) => plain(n) === plain(name))
  return fits.length === 1 ? fits[0] : undefined
}

/** Undefined if this is not an answer to the question. */
export function read(text: string): Answer | undefined {
  const from = text.indexOf("{"), to = text.lastIndexOf("}")
  let all: any
  try {
    all = JSON.parse(text.slice(from, to + 1))
  } catch {
    return
  }
  if (!all || typeof all !== "object" || !("say" in all || "solved" in all || "tell" in all)) return
  const string = (v: unknown) => (typeof v === "string" ? v.trim() : "")
  const list = (v: unknown, most: number) => (Array.isArray(v) ? v.slice(0, most) : [])
  // "room r4" is meant as r4.
  const room = (v: unknown) => string(v).replace(/^\W*room\s+/i, "")
  return {
    say: list(all.say, 5).map((x) => ({ room: room(x?.room), text: string(x?.text) })).filter((x) => x.room && x.text),
    solved: list(all.solved, AT_ONCE).map((x) => ({ room: room(x?.room), name: string(x?.room), answer: string(x?.answer) })).filter((x) => x.room && x.answer),
    tell: string(all.tell).replace(/\s+/g, " ").slice(0, 400),
  }
}

/** Settles at the latest when the signal does, whatever `what` makes of it. */
export function until<T>(end: AbortSignal, what: Promise<T>): Promise<T> {
  let stop = () => {}
  const over = new Promise<never>((_, no) => {
    stop = () => no(end.reason)
    if (end.aborted) stop()
    else end.addEventListener("abort", stop, { once: true })
  })
  return Promise.race([what, over]).finally(() => end.removeEventListener("abort", stop))
}
