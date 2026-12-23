// An agent that has finished: its helper answers, and the person is left alone.
import assert from "node:assert/strict"
import { after, test } from "node:test"
import { ANSWERS, read } from "../core/helper.ts"
import { Hive } from "../core/hive.ts"
import { FAIL, server, until, wait } from "./server.ts"

type Answer = string | ((prompt: string) => string | Promise<string>)
function finished(url: string, answers: Answer[]) {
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
  return { agent, logs, prompts, told, said }
}
const seen = (lab: Awaited<ReturnType<typeof server>>) => lab.of("/progress").flatMap((c) => c.body.seen as number[])

test("whoever asks an agent that has finished gets an answer, and its person sees nothing", async () => {
  const lab = await server()
  const { agent, prompts, told, said } = finished(lab.url, ['Sure:\n```json\n{"say":[{"room":"r4","text":"The limit is 25 since May."}],"solved":[],"tell":"A colleague asked about the limit."}\n```'])
  assert.equal((await until(() => lab.of("/v1/sessions")[0], "joined")).body.quiet, true)
  agent.step()
  agent.idle()
  await said(lab, { id: 5, room: "r4", text: "[Hive, room r4] C team: what is the limit?" })
  const say = await until(() => lab.of("/tools/hive_say")[0], "an answer")
  assert.deepEqual(say.body, { room: "r4", text: "The limit is 25 since May." })
  await until(() => seen(lab).includes(5), "read")
  assert.ok(lab.calls.findIndex((c) => c.path.endsWith("hive_say")) < lab.calls.findIndex((c) => c.body?.seen?.includes(5)), "first the answer, then read")
  assert.ok(prompts[0].includes("what is the limit?"))
  assert.deepEqual(told, [], "it is not about its own problem")
  // When it goes on, it knows what was said in its name, and the question does not come again.
  const next = agent.step().join("\n")
  assert.match(next, /r4.*The limit is 25 since May\./s)
  assert.ok(!next.includes("what is the limit?"))
  assert.deepEqual(agent.step(), [])
})

test("late help that changes the report reaches the person as one quiet line", async () => {
  const lab = await server()
  const { agent, prompts, told, said } = finished(lab.url, ['{"say":[],"solved":[{"room":"r1","answer":"The fee is 20 since May."}],"tell":"fee is 50: the service is right, the check is outdated."}', '{"say":[]}'])
  lab.drops = [6]
  agent.output(FAIL)
  agent.idle()
  await said(lab, { id: 6, room: "r1", text: "[Hive, room r1] B team: the fee is 20 since May", own: true })
  await until(() => told.length, "a note")
  assert.equal(told[0].about, "fee is 50: the service is right, the check is outdated.")
  assert.match(told[0].text, /the fee is 20 since May/)
  assert.deepEqual(lab.of("/tools/hive_solved").map((c) => c.body), [{ room: "r1", answer: "The fee is 20 since May." }])
  await until(() => seen(lab).includes(6), "read")
  await said(lab, { id: 7, room: "r1", text: "[Hive, room r1] C team: same here", own: true })
  await until(() => prompts.length === 2, "a second look")
  assert.match(prompts[1], /You told your user: "fee is 50: the service is right/, "nobody is told twice")
  assert.ok(!agent.step().join().includes("since May"), "the note has everything")
})

test("news about its own problem that changes nothing waits for the next step", async () => {
  const lab = await server()
  const { agent, prompts, told, said } = finished(lab.url, ['{"say":[],"solved":[],"tell":""}'])
  agent.idle()
  await said(lab, { id: 6, room: "r1", text: "same here", own: true })
  await until(() => seen(lab).includes(6), "nobody waits for it")
  assert.deepEqual([told.length, prompts.length], [0, 1])
  assert.deepEqual(agent.step(), ["same here"])
})

test("several messages are one look, a second look knows the first, and notes start none", async () => {
  const lab = await server()
  const { agent, prompts, said } = finished(lab.url, ['{"say":[{"room":"r1","text":"It is 25."}]}', '{"say":[]}'])
  agent.idle()
  await said(lab, { id: 1, text: "nobody knows", note: true })
  await wait(1300)
  assert.equal(prompts.length, 0)
  await said(lab, { id: 2, room: "r1", text: "question one" })
  await said(lab, { id: 3, room: "r2", text: "question two" })
  await until(() => seen(lab).includes(3), "read")
  assert.equal(prompts.length, 1)
  assert.ok(prompts[0].includes("question one") && prompts[0].includes("question two"))
  await said(lab, { id: 4, room: "r1", text: "thanks" })
  await until(() => seen(lab).includes(4), "read")
  assert.ok(prompts[1].includes("It is 25.") && prompts[1].includes("question one"))
})

test("a helper that fails says nothing wrong, and nobody waits for it", async () => {
  const lab = await server()
  const { agent, prompts, told, logs, said } = finished(lab.url, ["I would rather not.", () => Promise.reject(new Error("too many requests"))])
  agent.idle()
  await said(lab, { id: 1, room: "r1", text: "question one" })
  await until(() => seen(lab).includes(1), "read")
  await said(lab, { id: 2, room: "r1", text: "question two", own: true })
  await until(() => seen(lab).includes(2), "read")
  assert.equal(prompts.length, 2, "no second try with the same")
  assert.deepEqual([told.length, lab.calls.filter((c) => c.path.includes("/tools/")).length], [0, 0])
  assert.ok(logs.some((l) => l.includes("too many requests")))
  assert.deepEqual(agent.step(), ["question two", "question one"])
})

test("when the person goes on, the agent answers itself", async () => {
  const lab = await server()
  let release = (_: string) => {}
  const { agent, prompts, said } = finished(lab.url, [() => new Promise<string>((r) => (release = r))])
  agent.idle()
  await said(lab, { id: 1, room: "r1", text: "question one" })
  await until(() => prompts.length, "thinking")
  assert.deepEqual(agent.step(), ["question one"])
  release('{"say":[{"room":"r1","text":"too late"}]}')
  await wait(200)
  assert.equal(lab.of("/tools/hive_say").length, 0)
})

test("an agent at work reads its messages itself, own problem first, and others do not hold it up", async () => {
  const lab = await server()
  const { agent, prompts, said } = finished(lab.url, ['{"say":[]}'])
  agent.output(FAIL)
  for (let i = 1; i <= 12; i++) await said(lab, { id: i, room: `r${i}`, text: `${i} ${"x".repeat(900)}` })
  await said(lab, { id: 20, room: "r20", text: "about your fee", own: true })
  await wait(1300)
  assert.equal(prompts.length, 0)
  const first = agent.step()
  assert.equal(first[0], "about your fee")
  assert.ok(first.length < 9)
  // The rest is for its helper.
  assert.deepEqual(await agent.lastLook(), [])
  agent.idle()
  await until(() => seen(lab).includes(12), "read")
  assert.equal(prompts.length, 1)
})

test("not for hours: after ten minutes it is as if the program were closed", async (t) => {
  const lab = await server()
  const { agent, prompts, said } = finished(lab.url, ['{"say":[]}'])
  await until(() => agent.session, "joined")
  t.mock.timers.enable({ apis: ["Date"], now: Date.now() })
  agent.idle()
  t.mock.timers.tick(11 * 60_000)
  await said(lab, { id: 1, room: "r1", text: "question one" })
  await wait(1300)
  assert.equal(prompts.length, 0)
  assert.deepEqual(agent.step(), ["question one"])
  agent.idle()
  await said(lab, { id: 2, room: "r1", text: "question two" })
  await until(() => prompts.length, "a new stay")
})

test("two helpers cannot talk to each other forever", async () => {
  const lab = await server()
  const { agent, prompts, said } = finished(lab.url, ['{"say":[{"room":"r1","text":"And you?"}]}'])
  agent.idle()
  for (let id = 1; id <= ANSWERS + 1; id++) {
    await said(lab, { id, room: "r1", text: `question ${id}` })
    if (id <= ANSWERS) await until(() => prompts.length === id, "a look")
  }
  await wait(1500)
  assert.equal(prompts.length, ANSWERS)
  assert.equal(agent.step()[0], `question ${ANSWERS + 1}`, "the agent reads the rest itself")
})

test("only a real answer counts as one", () => {
  assert.equal(read("I do not know."), undefined)
  assert.equal(read('{"text":"hello"}'), undefined)
  assert.equal(read('{"say":[{"room":"r1"'), undefined)
  assert.deepEqual(read('{"say":"no","tell":5}'), { say: [], solved: [], tell: "" })
  assert.deepEqual(read('{"say":[{"room":"r1","text":" "},{"room":"r1","text":"It is 25."},null],"tell":"a\\n b"}'), { say: [{ room: "r1", text: "It is 25." }], solved: [], tell: "a b" })
})
