// What a person has put on their PC only starts Hive. The program that runs is the one of the Hive server, so when the admin
// updates the server, everybody has the new version at the next start, and nobody has to do anything.
//
// An installed file is never replaced, perhaps for years. So this stays the same for ever: the server hands out each program at
// /clients/<name>, its first line fits PROGRAM, and it has an export named "run".
import { createHash, randomUUID } from "node:crypto"
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs"
import os from "node:os"
import path from "node:path"
import { pathToFileURL } from "node:url"
import { checkUrl } from "./connection.ts"

/** The first line of a program. Hive 0.1.0 has none of this: its program starts by itself when it is loaded. */
export const PROGRAM = /^\/\/ Hive .*, updates itself\./

type Program = { run(...args: any[]): any }

/** Where the last program of this server is kept. Not next to the installed file, because that may be in a repository. */
export function cached(url: string, name: string) {
  const base = process.env.XDG_CACHE_HOME || path.join(os.homedir(), ".cache")
  return path.join(base, "hive", createHash("sha256").update(url).digest("hex").slice(0, 16), name)
}

/** The program to run instead of the installed one, or nothing if that one is right. */
export async function newest({ url = "", name, own, update = true, log, seconds = 3 }: { url?: string; name: string; own: string; update?: boolean; log: (text: string) => void; seconds?: number }): Promise<Program | undefined> {
  let from: string
  try {
    // Without HTTPS somebody on the way could put in a program of their own. So allowHttp does not count here.
    from = checkUrl(url)
  } catch {
    return
  }
  if (!update) return
  const file = cached(from, name)
  try {
    const response = await fetch(`${from}/clients/${name}`, { redirect: "error", signal: AbortSignal.timeout(seconds * 1000) })
    const text = await response.text()
    if (response.ok && PROGRAM.test(text)) {
      if (text === readFileSync(own, "utf8").replaceAll("\r\n", "\n")) return void rmSync(file, { force: true })
      if (!existsSync(file) || text !== readFileSync(file, "utf8")) {
        const part = `${file}.${randomUUID()}`
        mkdirSync(path.dirname(file), { recursive: true, mode: 0o700 })
        try {
          writeFileSync(part, text, { mode: 0o600 })
          renameSync(part, file)
        } finally {
          rmSync(part, { force: true })
        }
      }
    }
  } catch {
    // The server is away or the file is in use: the last program has to do.
  }
  if (!existsSync(file)) return
  try {
    const program = await import(pathToFileURL(file).href)
    if (typeof program.run !== "function") throw new Error("it has nothing to run")
    return program
  } catch (error) {
    log(`The program of the Hive server does not start, so the installed one runs: ${(error as Error).message}`)
    rmSync(file, { force: true })
  }
}
