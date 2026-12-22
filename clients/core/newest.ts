// What a person has put on their PC only starts Hive. The program that runs is the one of the Hive server, so when the admin
// updates the server, everybody has the new version at the next start, and nobody has to do anything.
//
// An installed file is never replaced, perhaps for years. What may never change because of that is in docs/ARCHITECTURE.md.
import { createHash, randomUUID } from "node:crypto"
import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs"
import os from "node:os"
import path from "node:path"
import { pathToFileURL } from "node:url"
import pkg from "../package.json" with { type: "json" }
import { checkUrl } from "./connection.ts"

/** The first line of a program. Hive 0.1.0 has none of this: its program starts by itself when it is loaded. */
export const PROGRAM = /^\/\/ Hive .*, updates itself\./

type Run = (...args: any[]) => any
type Options = { url?: string; name: string; update?: boolean; log: (text: string) => void; seconds?: number }

/** The folder for the programs of this server. Not next to the installed file, because that may be in a repository. */
export function kept(url: string, name: string) {
  const base = process.env.XDG_CACHE_HOME || path.join(os.homedir(), ".cache")
  return path.join(base, "hive", createHash("sha256").update(url).digest("hex").slice(0, 16), name)
}

function content(file: string) {
  try {
    return readFileSync(file, "utf8")
  } catch {
    return ""
  }
}

/** All of the file or nothing of it, also when many sessions start at the same moment. */
function keep(file: string, text: string) {
  if (content(file) === text) return
  mkdirSync(path.dirname(file), { recursive: true, mode: 0o700 })
  const part = `${file}.${randomUUID()}`
  try {
    writeFileSync(part, text, { mode: 0o600 })
    renameSync(part, file)
  } catch (error) {
    rmSync(part, { force: true })
    if (content(file) !== text) throw error // otherwise another session was faster, and Windows does not replace a file that is being read
  }
}

/** The program that the server has now, or nothing. */
async function download(url: string, name: string, seconds: number, log: Options["log"]) {
  if (url.startsWith("https:") && process.env.NODE_TLS_REJECT_UNAUTHORIZED === "0") {
    log("Hive does not update itself, because NODE_TLS_REJECT_UNAUTHORIZED=0 turns off the check of certificates. Anybody on the way could send a program.")
    return ""
  }
  try {
    // The version is for a server that once has to know how old the installed file is. It cannot be added later.
    const response = await fetch(`${url}/clients/${name}`, { headers: { "user-agent": `hive/${pkg.version}` }, redirect: "error", signal: AbortSignal.timeout(seconds * 1000) })
    const text = await response.text()
    return response.ok && PROGRAM.test(text) ? text : ""
  } catch {
    return "" // The server is away. The connection says that.
  }
}

/** Runs the program of the server. If that does not work, the last one that worked, otherwise the installed one. */
export async function start({ url = "", name, update = true, log, seconds = 3 }: Options, installed: Run, ...args: unknown[]) {
  let from = ""
  try {
    // Without HTTPS somebody on the way could put in a program of their own. So allowHttp does not count here.
    if (update) from = checkUrl(url)
  } catch {}
  if (!from) return installed(...args)

  const files: string[] = []
  let last = "" // the file with the name of the last program that worked
  try {
    const folder = kept(from, name)
    last = path.join(folder, "last")
    const good = content(last)
    if (good) files.push(path.join(folder, good))
    const text = await download(from, name, seconds, log)
    if (text) {
      // Named after what is in it. So a bad program replaces nothing, and an agent that runs for days can load the next one.
      const file = path.join(folder, createHash("sha256").update(text).digest("hex").slice(0, 16) + path.extname(name))
      keep(file, text)
      if (file !== files[0]) files.unshift(file)
    }
  } catch (error) {
    log(`Hive does not update itself, because it cannot keep its program on this PC: ${(error as Error).message}`)
  }
  for (const file of files) {
    let result: unknown
    try {
      const program = await import(pathToFileURL(file).href)
      if (typeof program.run !== "function") throw new Error("it has nothing to run")
      result = await program.run(...args)
    } catch (error) {
      log(`A program of the Hive server does not start, so an older one runs: ${(error as Error)?.message ?? error}`)
      continue
    }
    try {
      keep(last, path.basename(file))
    } catch (error) {
      log(`The new program runs, but Hive cannot remember it: ${(error as Error).message}`)
    }
    return result
  }
  return installed(...args)
}
