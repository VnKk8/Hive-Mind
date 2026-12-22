// All agents of one running program share one connection.
import { randomUUID } from "node:crypto"
import { Agent, type AgentOptions } from "./agent.ts"
import { Connection, type ConnectionOptions } from "./connection.ts"

export class Hive {
  readonly connection: Connection
  readonly #client = randomUUID()
  readonly #agents = new Map<string, Agent>()

  constructor(options: Omit<ConnectionOptions, "client">) {
    this.connection = new Connection({ ...options, client: this.#client })
  }

  /** `key` names the agent inside the program, for example the id of its session. */
  agent(key: string, options: AgentOptions): Agent {
    let agent = this.#agents.get(key)
    if (agent) return agent
    agent = new Agent(this.connection, this.#client, options)
    this.#agents.set(key, agent)
    // The stream comes first: then nothing can be said to an agent before somebody listens.
    this.connection.listen(
      (push) => {
        for (const a of this.#agents.values()) if (a.session === push.session) a.receive(push)
      },
      () => {
        for (const a of this.#agents.values()) a.back()
      },
    )
    agent.join().catch((error) => options.log?.(String(error?.message ?? error)))
    return agent
  }

  known(key: string) {
    return this.#agents.get(key)
  }

  remove(key: string) {
    this.#agents.get(key)?.close()
    this.#agents.delete(key)
  }

  close() {
    for (const key of [...this.#agents.keys()]) this.remove(key)
    setTimeout(() => this.connection.close(), 500)
  }
}
