// A small stand-in for the Hive server.
import { createServer, type ServerResponse } from "node:http"
import type { AddressInfo } from "node:net"
import { after } from "node:test"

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
    calls, streams, known: new Set<string>(), news: [] as { id: number; room?: string; text: string; note?: boolean; own?: boolean }[], drops: [] as number[], unsettled: [] as string[], waits: 0, slow: 0, say: "SENT.", hang: false, refuse: false, lost: false, team: "A",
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
    if (path.endsWith("hive_solved")) lab.push({ type: "drop", session: path.split("/")[3], ids: lab.drops })
    if (lab.hang) return
    if (path.endsWith("/hive_say") && lab.say !== "SENT.") return answer(200, { text: lab.say })
    if (path.includes("/tools/")) return setTimeout(() => answer(200, { text: path.endsWith("hive_profile") ? "SAVED." : "SENT." }), path.endsWith("hive_solved") ? 50 : path.endsWith("hive_say") ? lab.slow : 0)
    if (lab.lost && path.endsWith("/progress")) return void request.socket.destroy()
    if (path.endsWith("/progress") && calls.at(-1)!.body.idle) return answer(200, { unsettled: lab.unsettled })
    if (path.endsWith("/last-look")) return void setTimeout(() => answer(200, { messages: lab.news, waited_ms: lab.waits }), lab.waits)
    answer(204)
  })
  await new Promise<void>((done) => http.listen(0, "127.0.0.1", done))
  lab.url = `http://127.0.0.1:${(http.address() as AddressInfo).port}`
  after(lab.stop)
  return lab
}
