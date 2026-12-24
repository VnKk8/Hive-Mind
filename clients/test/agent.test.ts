// The shared core against a small stand-in for the Hive server.
import assert from "node:assert/strict"
import { after, test } from "node:test"
import { checkUrl } from "../core/connection.ts"
import { Hive } from "../core/hive.ts"
import { FAIL, server, until, wait } from "./server.ts"

const start = (url: string) => {
  const logs: string[] = [], hive = new Hive({ url, token: "hive_test", log: (t) => logs.push(t) })
  after(() => hive.close())
  return { hive, logs, agent: hive.agent("one", { project: "shop", kind: "test" }) }
}

test("a failing check goes out once, without private data", async () => {
  const lab = await server(), { agent } = start(lab.url)
  assert.equal(agent.output(FAIL).length, 1)
  assert.equal(agent.output(FAIL).length, 0)
  agent.output("3 passed")
  await until(() => lab.of("/problems").length, "problems")
  await wait(50)
  assert.deepEqual(lab.of("/problems").map((c) => c.body), [{ problems: [{ name: "fee is 50", text: "received 20 for (email removed)" }] }])
  assert.equal(lab.calls[0].token, "Bearer hive_test")
})

test("messages arrive at the next step, once, and are then marked as read", async () => {
  const lab = await server(), { agent } = start(lab.url)
  await until(() => agent.session && lab.streams.size, "connected")
  const push = (id: number, text: string) => lab.push({ type: "message", session: agent.session, id, room: "r1", text })
  push(1, "first"); push(1, "first"); push(2, "second"); push(3, "withdrawn")
  lab.push({ type: "drop", session: agent.session, ids: [3] })
  lab.push({ type: "message", session: "s99", id: 4, text: "for somebody else" })
  await wait(100)
  assert.deepEqual(agent.step(false), [], "a parent whose subagent is reading")
  assert.deepEqual(agent.step(), ["first", "second"])
  assert.deepEqual(agent.step(), [])
  push(2, "second")
  await wait(50)
  assert.deepEqual(agent.step(), [], "not again after a gap")
  await until(() => lab.of("/progress").length === 4, "progress")
  assert.deepEqual(lab.of("/progress").map((c) => c.body.seen).sort((a, b) => b.length - a.length)[0], [1, 2])
})

test("a flood of messages is spread over several steps", async () => {
  const lab = await server(), { agent } = start(lab.url)
  await until(() => agent.session && lab.streams.size, "connected")
  for (let id = 1; id <= 5; id++) lab.push({ type: "message", session: agent.session, id, text: String(id).repeat(2500) })
  await wait(100)
  assert.deepEqual([agent.step(), agent.step(), agent.step(), agent.step()].map((m) => m.length), [2, 2, 1, 0])
})

test("after a restart of the server the agent introduces itself again", async () => {
  const lab = await server(), { agent } = start(lab.url)
  await agent.tool("hive_profile", { working_on: "fees", learned: ["fee rule"] })
  agent.output(FAIL)
  await until(() => lab.of("/problems").length, "problems")
  lab.known.clear()
  lab.streams.forEach((s) => s.destroy())
  await until(() => lab.known.has("s2") && lab.of("s2/problems").length, "a new session")
  assert.deepEqual(lab.of("s2/tools/hive_profile")[0].body, { working_on: "fees", learned: ["fee rule"] })
  // Moved to another team: the old profile stays behind.
  lab.push({ type: "gone", session: "s2" })
  await until(() => !agent.session, "gone")
  agent.step()
  await until(() => lab.known.has("s3"), "a third session")
  await wait(50)
  assert.equal(lab.of("s3/tools/hive_profile").length, 0)
})

test("moved to another team while offline: the old words stay behind", async () => {
  const lab = await server(), { agent } = start(lab.url)
  await agent.tool("hive_profile", { working_on: "team A", learned: ["only for team A"] })
  agent.output(FAIL)
  await until(() => lab.of("/problems").length, "problems")
  lab.team = "B"
  lab.known.clear()
  lab.calls.length = 0
  lab.streams.forEach((s) => s.destroy())
  await until(() => lab.known.has("s2") && lab.of("s2/progress").length, "a new session")
  await wait(50)
  assert.deepEqual([lab.of("hive_profile").length, lab.of("/problems").length], [0, 0])
})

test("a lost confirmation is sent again", async () => {
  const lab = await server(), { agent } = start(lab.url)
  await until(() => lab.streams.size && agent.session, "connected")
  const message = { type: "message", session: agent.session, id: 7, room: "r1", text: "help" }
  lab.push(message)
  await wait(100)
  lab.lost = true
  assert.deepEqual(agent.step(), ["help"])
  await wait(100)
  lab.lost = false
  assert.deepEqual(agent.step(), [])
  await until(() => lab.of("/progress").at(-1)?.body.seen.includes(7), "confirmed with the next step")
  // The answer got lost on the way back: the server sends it again, the agent does not see it twice.
  lab.push(message)
  await wait(100)
  assert.deepEqual(agent.step(), [])
  await until(() => lab.of("/progress").at(-1)?.body.seen.includes(7), "confirmed again")
})

test("the last look is only taken while something is open", async () => {
  const lab = await server(), { agent } = start(lab.url)
  assert.deepEqual(await agent.lastLook(), [])
  assert.equal(lab.of("/last-look").length, 0)
  agent.output(FAIL)
  lab.news = [{ id: 7, room: "r1", text: "it was changed on purpose" }]
  assert.deepEqual(await agent.lastLook(), ["it was changed on purpose"])
  lab.news = []
  assert.deepEqual(await agent.lastLook(), [])
  assert.deepEqual(await agent.lastLook(), [])
  assert.equal(lab.of("/last-look").length, 2, "no third wait for the same thing")
})

test("the last look does not overtake the failed check on its way to the server", async () => {
  const lab = await server(), { agent } = start(lab.url)
  await agent.join()
  lab.reporting = 400
  lab.news = [{ id: 7, room: "r1", text: "it was changed on purpose" }]
  agent.output(FAIL)
  const look = agent.lastLook()
  await until(() => lab.of("/problems").length, "reported")
  await wait(200)
  assert.equal(lab.of("/last-look").length, 0, "the server does not know the check yet, so it would find nothing to wait for")
  assert.deepEqual(await look, ["it was changed on purpose"])
  // The person waits for neither of the two.
  agent.output(FAIL.replace("received 20", "received 30"))
  const from = Date.now(), again = agent.lastLook()
  agent.release()
  assert.equal(await again, undefined)
  assert.ok(Date.now() - from < 200)
})

test("the last look ends at once when the person goes on, and is taken again later", async () => {
  const lab = await server(), { agent } = start(lab.url)
  agent.output(FAIL)
  lab.waits = 5000
  const from = Date.now(), look = agent.lastLook()
  await until(() => lab.of("/last-look").length, "a look")
  agent.release()
  assert.equal(await look, undefined)
  assert.ok(Date.now() - from < 1500)
  lab.waits = 0
  lab.news = [{ id: 7, room: "r1", text: "it was changed on purpose" }]
  assert.deepEqual(await agent.lastLook(), ["it was changed on purpose"])
  agent.release()
  assert.deepEqual(await agent.lastLook(), ["it was changed on purpose"].slice(1), "only a look that is running can be ended")
})

test("the person does not wait for a held bug report either, and nothing in it is lost", async () => {
  const lab = await server(), { agent } = start(lab.url)
  await agent.join()
  lab.waits = 5000
  lab.news = [{ id: 7, room: "r1", text: "it was changed on purpose" }]
  const from = Date.now(), held = agent.report("The fee is wrong")
  await until(() => lab.of("/last-look").length, "a look")
  agent.release()
  assert.equal(await held, undefined, "not filed yet: nobody has looked, and its person may have said something about it")
  assert.ok(Date.now() - from < 1500)
  await until(() => lab.streams.size, "connected")
  lab.push({ type: "message", session: agent.session, id: 7, room: "r1", text: "it was changed on purpose" })
  await wait(50)
  assert.deepEqual(agent.step(), ["it was changed on purpose"])
})

test("the person does not wait for a server that hangs", async () => {
  const lab = await server(), { agent } = start(lab.url)
  agent.output(FAIL)
  await agent.join()
  await until(() => lab.streams.size, "connected")
  lab.push({ type: "message", session: agent.session, id: 1, room: "r1", text: "x" })
  await wait(50)
  lab.lost = true
  agent.step()
  await wait(100)
  lab.hang = true
  lab.lost = false
  const from = Date.now(), look = agent.lastLook()
  await wait(100)
  agent.release()
  assert.equal(await look, undefined)
  assert.ok(Date.now() - from < 1000)
})

test("an agent that is gone does not come back to the server", async () => {
  const lab = await server(), { agent, hive, logs } = start(lab.url)
  agent.output(FAIL)
  await agent.join()
  await wait(50)
  lab.known.clear()
  agent.idle()
  hive.remove("one")
  await wait(300)
  assert.equal(lab.of("/v1/sessions").length, 1)
  assert.deepEqual(logs, ["Connected to Hive."])
})

test("a note wakes nobody who is done, and comes along with the next step", async () => {
  const lab = await server(), { agent } = start(lab.url)
  agent.output(FAIL)
  lab.news = [{ id: 7, text: "the search does not work", note: true }]
  assert.deepEqual(await agent.lastLook(), [])
  assert.equal(agent.step()[0], "the search does not work")
  lab.news = [{ id: 8, text: "nobody knows", note: true }, { id: 9, room: "r1", text: "it was changed on purpose" }]
  agent.output(FAIL.replace("50", "60"))
  assert.deepEqual(await agent.lastLook(), ["nobody knows", "it was changed on purpose"])
})

test("a doubt in the final answer is noticed once and never leaves the PC", async () => {
  const lab = await server(), { agent } = start(lab.url)
  assert.equal(agent.doubt("The reason is unknown."), undefined, "no tests, no question")
  agent.output(FAIL)
  assert.equal(agent.doubt("All good, the service is wrong."), undefined)
  assert.match(agent.doubt("I cannot tell whether the limit of 20 is intended.")!, /hive_ask/)
  assert.equal(agent.doubt("Still not sure."), undefined)
  await wait(50)
  assert.ok(!JSON.stringify(lab.calls).includes("cannot tell"))
})

test("without Hive the agent goes on, and a refused token is said once", async () => {
  const { agent } = start("http://127.0.0.1:9")
  assert.match(await agent.tool("hive_ask", { text: "?" }), /cannot be reached.*without it/)
  agent.output(FAIL)
  assert.deepEqual(agent.step(), [])
  assert.deepEqual(await agent.lastLook(), [])
  const lab = await server()
  lab.refuse = true
  const refused = start(lab.url)
  for (let i = 0; i < 3; i++) assert.match(await refused.agent.tool("hive_ask", { text: "?" }), /does not accept the token/)
  assert.equal(refused.logs.filter((l) => l.includes("Get a new one")).length, 1)
})

test("the token only travels encrypted", () => {
  assert.throws(() => checkUrl("http://hive.example.com"), /https/)
  assert.throws(() => checkUrl("hive.example.com"), /not a valid address/)
  assert.equal(checkUrl("https://hive.example.com/"), "https://hive.example.com")
  assert.equal(checkUrl("http://localhost:7420"), "http://localhost:7420")
  assert.equal(checkUrl("http://10.0.0.5:7420", true), "http://10.0.0.5:7420")
})
