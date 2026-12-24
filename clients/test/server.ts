// A small stand-in for the Hive server.
import { createServer, type ServerResponse } from "node:http"
import type { AddressInfo } from "node:net"
import { after } from "node:test"
import { Hive } from "../core/hive.ts"

export const FAIL = `[qa-result] {"check":"fee is 50","status":"FAIL","observed":"received 20 for kim@example.com"}`
export const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
export async function until<T>(get: () => T | undefined | false, what: string): Promise<T> {
  for (let i = 0; i < 300; i++) {
    const value = get()
    if (value) return value
    await wait(20)
  }
  throw new Error(`never happened: ${what}`)
}

type Call = { path: string; body: any; token?: string }
export async function server() {
  const calls: Call[] = [], streams = new Set<ServerResponse>()
  let sessions = 0
  const lab = {
    calls, streams, known: new Set<string>(), news: [] as { id: number; room?: string; text: string; note?: boolean; own?: boolean }[], drops: [] as number[], unsettled: [] as string[], open: [] as string[], unclear: "", waits: 0, slow: 0, reporting: 0, say: "SENT.", hang: false, refuse: false, lost: false, team: "A",
    of: (end: string) => calls.filter((c) => c.path.endsWith(end)),
    push: (push: unknown) => streams.forEach((s) => s.write(`data: ${JSON.stringify(push)}\n\n`)),
    url: "",
    stop: () => (http.closeAllConnections(), http.close()),
  }
  const http = createServer(async (request, response) => {
    let raw = ""
    for await (const chunk of request) raw += chunk
    const path = request.url!, answer = (status: number, body?: unknown) => void response.writeHead(status, { "content-type": "application/json" }).end(body === undefined ? undefined : JSON.stringify(body))
    if (lab.refuse) return answer(401, { error: "no" })
    if (path.startsWith("/v1/stream")) {
      response.writeHead(200, { "content-type": "text/event-stream" }).write(": hello\n\n")
      streams.add(response)
      return void response.on("close", () => streams.delete(response))
    }
    calls.push({ path, body: raw ? JSON.parse(raw) : undefined, token: request.headers.authorization })
    if (path === "/v1/sessions") {
      const session = `s${++sessions}`
      lab.known.add(session)
      return answer(200, { session, name: "kim", team: lab.team, quiet: true })
    }
    if (!lab.known.has(path.split("/")[3])) return answer(404, { error: "unknown_session" })
    // A settled room closes, and what was unread in it is taken back.
    const body = calls.at(-1)!.body
    if (path.endsWith("hive_solved") && lab.unclear && body.room === lab.unclear) return answer(200, { text: "NOT SENT: fee is settled already.", open: lab.open })
    if (path.endsWith("hive_solved") && !body.report) lab.push({ type: "drop", session: path.split("/")[3], ids: lab.drops })
    if (path.endsWith("/problems")) for (const p of body.problems) if (!lab.open.includes(p.name)) lab.open.push(p.name)
    if (path.endsWith("hive_solved") && !body.report) {
      // The check that is given as the room, those that the answer names, or all.
      const named = lab.open.filter((name) => name === body.room || body.answer.includes(name))
      lab.open = lab.open.filter((name) => named.length && !named.includes(name))
    }
    if (lab.hang) return
    if (path.endsWith("/hive_say") && lab.say !== "SENT.") return answer(200, { text: lab.say })
    if (path.includes("/tools/")) return setTimeout(() => answer(200, { text: path.endsWith("hive_profile") ? "SAVED." : "SENT.", open: path.endsWith("hive_solved") ? lab.open : null }), path.endsWith("hive_solved") ? 50 : path.endsWith("hive_say") ? lab.slow : 0)
    if (lab.lost && path.endsWith("/progress")) return void request.socket.destroy()
    if (path.endsWith("/progress") && body.idle) return answer(200, { unsettled: lab.unsettled })
    if (path.endsWith("/problems") && lab.reporting) return void setTimeout(() => answer(204), lab.reporting)
    if (path.endsWith("/last-look")) return void setTimeout(() => answer(200, { messages: lab.news, waited_ms: lab.waits }), lab.waits)
    answer(204)
  })
  await new Promise<void>((done) => http.listen(0, "127.0.0.1", done))
  lab.url = `http://127.0.0.1:${(http.address() as AddressInfo).port}`
  after(lab.stop)
  return lab
}

/** An agent with a helper that gives these answers, one after the other. */
type Answer = string | ((prompt: string) => string | Promise<string>)
export function finished(url: string, answers: Answer[]) {
  const logs: string[] = [], prompts: string[] = [], told: { text: string; about: string }[] = []
  const hive = new Hive({ url, token: "hive_test", log: (t) => logs.push(t) })
  after(() => hive.close())
  const quiet = {
    think: async (prompt: string) => {
      prompts.push(prompt)
      const next = answers[Math.min(prompts.length, answers.length) - 1]
      return typeof next === "string" ? next : next(prompt)
    },
    notify: async (text: string, about: string) => void told.push({ text, about }),
  }
  const agent = hive.agent("one", { project: "shop", kind: "test", quiet, log: (t) => logs.push(t) })
  const said = async (lab: Awaited<ReturnType<typeof server>>, message: object) => {
    await until(() => agent.session && lab.streams.size, "connected")
    lab.push({ type: "message", session: agent.session, ...message })
  }
  return { hive, agent, logs, prompts, told, said }
}
