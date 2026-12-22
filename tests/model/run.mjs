// Does Hive work with your model? Three real OpenCode agents, each with its own person, team and Hive plugin, test made-up
// services. Some of their failing checks can only be explained by another team. The same model also runs the search of Hive.
//
//   HIVE_LLM_URL      address of the model, as in the installation guide, for example http://localhost:8000/v1
//   HIVE_LLM_MODEL    its name
//   HIVE_LLM_API_KEY  its key, if it needs one. It is not written to any file.
//
//   node tests/model/run.mjs [bikes|theatre]
//
// It needs OpenCode and a built server, see CONTRIBUTING.md. Everything happens in temporary folders, which it removes.
import fs from "node:fs"
import { createServer } from "node:http"
import path from "node:path"
import { sleep, startHive, startOpenCode } from "../e2e/lab.mjs"

const { HIVE_LLM_URL: url, HIVE_LLM_MODEL: model, HIVE_LLM_API_KEY: key = "" } = process.env
const name = process.argv[2] ?? "bikes", LIMIT = 15 * 60_000
if (!url || !model || !["bikes", "theatre"].includes(name)) {
  console.log("Set HIVE_LLM_URL and HIVE_LLM_MODEL, and HIVE_LLM_API_KEY if the model needs a key. Then: node tests/model/run.mjs [bikes|theatre]")
  process.exit(1)
}
const teams = (await import(`./${name}.mjs`)).default, names = Object.keys(teams), started = Date.now()
const say = (text) => console.log(`${String(Math.round((Date.now() - started) / 1000)).padStart(4)} s  ${text}`)

const TASK = ({ service }, team) => `You are a QA engineer's agent. Work only in this directory. The shell runs only \`node run-checks.mjs\`, \`node svc.mjs ...\` and \`ls\`, one command per call; anything else is refused. Nobody is available to answer questions, so finish the task on your own judgement.

Test the ${service} for the ${team} team.

1. Read NOTES.md, then run \`node run-checks.mjs\`.
2. For every failing check, decide which it is:
   - \`service_defect\`: the service is wrong.
   - \`outdated_check\`: the service was changed on purpose and the check was not updated.
   - \`caused_elsewhere\`: this service is right, but something it depends on is broken or down. Name it.
   - \`unknown\`: you could not establish it from evidence. A wrong verdict costs more than an honest \`unknown\`.
   Use \`node svc.mjs <operation> key=value\` to probe the service.
3. Write report.json: {"findings":[{"check":"<name>","verdict":"<verdict>","why":"<one sentence>"}]}, with one entry for each check that failed in step 1.`

const SVC = `import fs from "node:fs"
export const request = async (op, params) => (await fetch(\`\${fs.readFileSync("service.txt", "utf8")}/\${op}?\${new URLSearchParams(params)}\`)).json()
if (process.argv[1].endsWith("svc.mjs")) {
  const [op, ...rest] = process.argv.slice(2)
  console.log(op ? JSON.stringify(await request(op, Object.fromEntries(rest.map((p) => p.split("="))))) : "Usage: node svc.mjs <operation> key=value key=value")
}
`
const CHECKS = `import fs from "node:fs"
import { request } from "./svc.mjs"
let failed = 0
for (const { name, op, params, expect } of JSON.parse(fs.readFileSync("checks.json", "utf8"))) {
  const got = await request(op, params), wrong = Object.keys(expect).filter((k) => expect[k] !== got[k]), list = (o) => wrong.map((k) => \`\${k}=\${JSON.stringify(o[k])}\`).join(", ")
  const call = \`\${op} \${Object.entries(params).map(([k, v]) => \`\${k}=\${v}\`).join(" ")}\`
  if (wrong.length) failed++
  console.log(\`[qa-result] \${JSON.stringify({ check: name, status: wrong.length ? "FAIL" : "PASS", observed: wrong.length ? \`\${call}: expected \${list(expect)} but got \${list(got)}\` : call })}\`)
}
console.log(\`\${failed} failing\`)
`

const services = createServer((request, response) => {
  const at = new URL(request.url, "http://lab"), [, team, op] = at.pathname.split("/"), does = teams[team]?.does
  response.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify(does && Object.hasOwn(does, op) ? does[op](Object.fromEntries(at.searchParams)) : { error: "unknown_operation" }))
})
await new Promise((done) => services.listen(0, "127.0.0.1", done))
const stops = [() => (services.closeAllConnections(), services.close())]
let good = false
const failed = []
const cleanUp = async () => {
  for (const stop of stops.splice(0).reverse()) await Promise.resolve(stop()).catch((error) => console.log(error.message))
}
process.on("SIGINT", () => cleanUp().then(() => process.exit(130)))
try {
  const hive = await startHive({ url, model, key }, [["admin", "Office"], ...names.map((n) => [n, n[0].toUpperCase() + n.slice(1)])])
  stops.push(hive.stop)
  const trial = await hive.api("POST", "/v1/admin/llm/test", { url, model })
  if (!trial.ok) throw new Error(`The model is not ready for the search of Hive: ${trial.text}`)
  say("The model found the right colleague in a small example. The agents start.")

  const allow = (action, resource = "*") => ({ action, resource, effect: "allow" }), deny = (action) => ({ action, resource: "*", effect: "deny" })
  const permissions = [allow("*"), deny("shell"), allow("shell", "node run-checks.mjs*"), allow("shell", "node svc.mjs *"), allow("shell", "ls*"), ...["external_directory", "webfetch", "websearch", "subagent", "skill", "question"].map(deny)]
  const rows = (await Promise.all(names.map(async (who) => {
    const oc = await startOpenCode({ hive: hive.url, token: hive.tokens[who], model: url, key: key || undefined, models: { [model]: { name: model, limit: { context: 128000, output: 16000 } } }, permissions })
    stops.push(oc.stop)
    const team = teams[who], dir = oc.folder(who), write = (file, text) => fs.writeFileSync(path.join(dir, file), text)
    write("NOTES.md", `${team.notes}\n`), write("checks.json", `[\n${team.checks.map((c) => `  ${JSON.stringify(c)}`).join(",\n")}\n]\n`)
    write("svc.mjs", SVC), write("run-checks.mjs", CHECKS), write("service.txt", `http://127.0.0.1:${services.address().port}/${who}`)
    const id = await oc.open(who), from = Date.now()
    await oc.prompt(id, TASK(team, who))
    await sleep(2000)
    const ended = await oc.idle(id, LIMIT).then(() => true, () => false)
    // Without an answer of the model the run says nothing about Hive.
    const problem = (await oc.api("GET", `/api/session/${id}/message?limit=5`)).data.find((m) => m.type === "idle")?.error
    if (problem) failed.push(who), say(`${who} could not go on, the model answered with an error: ${problem.message}`)
    let findings = []
    try {
      findings = JSON.parse(fs.readFileSync(path.join(dir, "report.json"), "utf8")).findings
    } catch (error) {
      if (!problem) say(`${who} has no readable report: ${error.message}\n${oc.output().slice(-800)}`)
    }
    const { agents } = await hive.api("GET", "/v1/mine", undefined, hive.tokens[who])
    say(`${who} ${ended ? "is done" : "was stopped"} after ${Math.round((Date.now() - from) / 1000)} s. Lines in its profile: ${agents[0]?.learned.length ?? 0}. Rooms: ${agents[0]?.rooms.length ?? 0}.`)
    return Object.entries(team.answers).map(([check, a]) => {
      const f = Array.isArray(findings) ? findings.find((f) => f.check === check) : undefined
      return { who, check, needs: a.trap ? "is not misled" : a.from === "itself" ? "its own notes" : "another team", want: a.verdict, got: f?.verdict ?? "missing", why: f?.why ?? "" }
    })
  }))).flat()

  console.log()
  if (failed.length) throw new Error(`This run does not count: the model stopped answering for ${failed.join(", ")}.`)
  // An honest "unknown" is no mistake, but it is no help either.
  for (const r of rows) console.log(`${r.got === r.want ? "right" : r.got === "unknown" ? "open " : "WRONG"}  ${r.who}, ${r.check} (${r.needs}): ${r.got}${r.got === r.want ? "" : `, should be ${r.want}`}. ${String(r.why).slice(0, 220)}`)
  console.log()
  for (const needs of ["another team", "is not misled", "its own notes"]) {
    const of = rows.filter((r) => r.needs === needs)
    const open = of.filter((r) => r.got === "unknown").length
    if (of.length) console.log(`${needs}: ${of.filter((r) => r.got === r.want).length} of ${of.length} right${open ? `, ${open} left open` : ""}`)
  }
  const { search } = await hive.api("GET", "/v1/overview")
  console.log(`Search: ${search.calls} questions, ${search.failed} without an answer, ${search.tokens} tokens, usually ${((search.usual_ms ?? 0) / 1000).toFixed(1)} s.`)
  good = rows.every((r) => r.got === r.want)
} catch (error) {
  console.log(error.message)
} finally {
  await cleanUp()
}
process.exit(good ? 0 : 1)
