// One secure connection from this program to the Hive server. It never throws into the program it lives in and never holds it up.

/** `note`: good to know, but it changes no answer. `own`: about a problem of this agent, not of a colleague. */
export type Message = { id: number; room?: string; text: string; note?: boolean; own?: boolean }
export type Push =
  | ({ type: "message"; session: string } & Message)
  | { type: "drop"; session: string; ids: number[] }
  /** The person changed teams or was removed: nothing the agent wrote before may come along. */
  | { type: "gone"; session: string }

export type ConnectionOptions = {
  url: string
  token: string
  /** Names this running program. One person can have several. */
  client: string
  allowHttp?: boolean
  log?: (text: string) => void
}

/** The server does not know the session, for example after a restart. */
export class Unknown extends Error {}
/** Hive cannot be used at the moment. The text can be shown to an agent. */
export class Away extends Error {}

const LOCAL = /^(localhost|127\.0\.0\.1|\[::1\])$/

export function checkUrl(url: string, allowHttp = false): string {
  let at: URL
  try {
    at = new URL(url)
  } catch {
    throw new Error(`"${url}" is not a valid address of a Hive server. Example: https://hive.example.com`)
  }
  if (at.protocol !== "https:" && !(at.protocol === "http:" && (allowHttp || LOCAL.test(at.hostname))))
    throw new Error("The Hive server needs an https address, because your token travels with every request. Set allowHttp to true only inside a network you trust.")
  return at.href.replace(/\/+$/, "")
}

export class Connection {
  readonly #url: string
  readonly #options: ConnectionOptions
  readonly #stop = new AbortController()
  #listening = false
  #refused = false
  #last = ""

  constructor(options: ConnectionOptions) {
    this.#url = checkUrl(options.url, options.allowHttp)
    this.#options = options
  }

  #log(text: string) {
    if (text !== this.#last) this.#options.log?.((this.#last = text))
  }

  async #fetch(path: string, init: RequestInit) {
    if (this.#refused) throw new Away("Hive does not accept the token.")
    const response = await fetch(this.#url + path, { ...init, redirect: "error", headers: { ...init.headers, authorization: `Bearer ${this.#options.token}` } }).catch(() => {
      throw new Away("Hive cannot be reached right now.")
    })
    if (response.status === 401) {
      if (!this.#refused) this.#log("Hive does not accept the token. Get a new one from your Hive admin and start again.")
      this.#refused = true
      throw new Away("Hive does not accept the token.")
    }
    return response
  }

  async call(method: string, path: string, body?: unknown, seconds = 10, end?: AbortSignal): Promise<Record<string, any>> {
    const signal = AbortSignal.any([this.#stop.signal, AbortSignal.timeout(seconds * 1000), ...(end ? [end] : [])])
    const response = await this.#fetch(path, { method, signal, headers: body === undefined ? {} : { "content-type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body) })
    const answer = response.status === 204 ? {} : await response.json().catch(() => ({}))
    if (response.status === 404 && answer.error === "unknown_session") throw new Unknown()
    if (!response.ok) throw new Away(typeof answer.error === "string" ? answer.error : `Hive answered with status ${response.status}.`)
    return answer
  }

  /** Opens the stream once and keeps it open. After a gap the server sends everything again that was not read. */
  listen(onPush: (push: Push) => void, onBack: () => void) {
    if (this.#listening) return
    this.#listening = true
    let opened = false
    void (async () => {
      for (let wait = 1; !this.#stop.signal.aborted && !this.#refused; wait = Math.min(wait * 2, 30)) {
        try {
          await this.#read(onPush, () => {
            wait = 1
            if (opened) onBack()
            opened = true
          })
        } catch {
          if (!this.#refused) this.#log("Hive cannot be reached right now. Trying again in the background.")
        }
        // Not all at the same moment when the server comes back.
        await this.#sleep((wait + Math.random()) * 1000)
      }
    })()
  }

  async #read(onPush: (push: Push) => void, onOpen: () => void) {
    const quiet = new AbortController()
    let timer = setTimeout(() => quiet.abort(), 20_000)
    try {
      const response = await this.#fetch(`/v1/stream?client=${encodeURIComponent(this.#options.client)}`, { signal: AbortSignal.any([this.#stop.signal, quiet.signal]) })
      if (!response.ok || !response.body) throw new Away("no stream")
      this.#log("Connected to Hive.")
      onOpen()
      let rest = ""
      const text = new TextDecoder()
      for await (const chunk of response.body as unknown as AsyncIterable<Uint8Array>) {
        // The server says something every 20 seconds. Silence means that the connection is dead.
        clearTimeout(timer)
        timer = setTimeout(() => quiet.abort(), 60_000)
        rest += text.decode(chunk, { stream: true })
        const lines = rest.split(/\r?\n/)
        rest = lines.pop()!
        for (const line of lines) {
          if (!line.startsWith("data:")) continue
          try {
            onPush(JSON.parse(line.slice(5)))
          } catch {}
        }
      }
    } finally {
      clearTimeout(timer)
    }
  }

  #sleep(ms: number) {
    return new Promise<void>((done) => {
      const timer = setTimeout(done, ms)
      ;(timer as { unref?: () => void }).unref?.()
      this.#stop.signal.addEventListener("abort", () => (clearTimeout(timer), done()), { once: true })
    })
  }

  close() {
    this.#stop.abort()
  }
}
