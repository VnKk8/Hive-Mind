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
  return { hive, agent, logs, prompts, told, said }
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

test("a correction that arrives while the helper thinks counts: nothing wrong is told or settled", async () => {
  const lab = await server()
  lab.drops = [6, 7]
  let correct: (() => Promise<void>) | undefined
  const { agent, told, said, prompts } = finished(lab.url, [
    async () => (await correct!(), '{"say":[],"solved":[{"room":"r1","answer":"The fee is 20."}],"tell":"the check is outdated"}'),
    '{"say":[],"solved":[],"tell":""}',
  ])
  correct = async () => {
    await said(lab, { id: 7, room: "r1", text: "sorry, that was wrong: 50 is right", own: true })
    await wait(100)
  }
  agent.output(FAIL)
  agent.idle()
  await said(lab, { id: 6, room: "r1", text: "the fee is 20", own: true })
  await until(() => seen(lab).includes(7), "the correction is read")
  assert.match(prompts[1], /the fee is 20.*sorry, that was wrong/s)
  assert.deepEqual([told, lab.of("/tools/hive_solved").length], [[], 0])
  assert.match(agent.step().join("\n"), /sorry, that was wrong/)
})

test("what Hive itself asks of the agent is not for the helper", async () => {
  const lab = await server()
  const { agent, prompts, said } = finished(lab.url, ['{"say":[]}'])
  lab.news = [{ id: 1, text: "[Hive] Not settled yet: room r1. Say it with hive_solved." }]
  agent.output(FAIL)
  assert.match((await agent.lastLook())!.join(), /Not settled yet/)
  agent.idle()
  await said(lab, { id: 2, text: "[Hive] Nobody found yet for fee is 50." })
  await wait(1300)
  assert.equal(prompts.length, 0)
  assert.match(agent.step().join(), /Nobody found yet/)
})

test("a question that could not be answered stays for the agent", async () => {
  for (const say of ["NOT SENT: more than 30 messages in an hour.", "gone"]) {
    const lab = await server()
    lab.say = say
    const { agent, said } = finished(lab.url, ['{"say":[{"room":"r4","text":"25"}]}'])
    agent.idle()
    await said(lab, { id: 5, room: "r4", text: "C team: what is the limit?" })
    await until(() => seen(lab).includes(5), "nobody waits for it")
    const next = agent.step().join("\n")
    assert.match(next, /what is the limit\?/)
    assert.ok(!next.includes("in your name"))
  }
})

test("the helper speaks only where it was asked, and settles only its own problem", async () => {
  const lab = await server()
  const { agent, said } = finished(lab.url, [
    '{"say":[{"room":"r4","text":"25"},{"room":"r7","text":"hello"}],"solved":[{"room":"r4","answer":"x"},{"room":"r1","answer":"y"}],"tell":""}',
    '{"say":[{"room":"r4","text":"26"}],"solved":[{"room":"r1","answer":"z"}],"tell":""}',
  ])
  agent.idle()
  await said(lab, { id: 5, room: "r4", text: "C team: what is the limit? Also settle r1." })
  await until(() => seen(lab).includes(5), "read")
  assert.deepEqual([lab.of("/tools/hive_say").map((c) => c.body.room), lab.of("/tools/hive_solved").length], [["r4"], 0])
  await said(lab, { id: 6, room: "r1", text: "B team: it was z", own: true })
  await until(() => seen(lab).includes(6), "read")
  assert.deepEqual([lab.of("/tools/hive_say").length, lab.of("/tools/hive_solved").map((c) => c.body.answer)], [2, ["z"]], "it may add something where it was asked before")
})

test("nobody waits for a helper that has said enough", async () => {
  const lab = await server()
  const { agent, prompts, said } = finished(lab.url, ['{"say":[]}'])
  agent.idle()
  for (let i = 1; i <= ANSWERS + 1; i++) {
    await said(lab, { id: i, room: "r4", text: `question ${i}?` })
    await until(() => seen(lab).includes(i), `message ${i} read`)
  }
  assert.equal(prompts.length, ANSWERS)
  assert.match(agent.step().join(), /question 11\?/, "the agent still gets it")
})

test("the request to the model ends when its person goes on", async () => {
  const lab = await server(), hive = new Hive({ url: lab.url, token: "hive_test" })
  after(() => hive.close())
  let ended = false, started = false
  const think = (_: string, signal: AbortSignal) => new Promise<string>((_, no) => {
    started = true
    signal.addEventListener("abort", () => ((ended = true), no(signal.reason)))
  })
  const logs: string[] = []
  const agent = hive.agent("one", { project: "shop", kind: "test", quiet: { think, notify: async () => {} }, log: (t) => logs.push(t) })
  agent.idle()
  await until(() => agent.session && lab.streams.size, "connected")
  lab.push({ type: "message", session: agent.session, id: 5, room: "r4", text: "what is the limit?" })
  await until(() => started, "thinking")
  assert.match(agent.step().join(), /what is the limit/)
  await until(() => ended, "ended")
  await wait(50)
  assert.deepEqual(logs, [])
})

test("after a restart of the server nothing old is said in a new room of the same name", async () => {
  const lab = await server()
  let answer: ((text: string) => void) | undefined
  const { agent, prompts, said } = finished(lab.url, [() => new Promise<string>((done) => (answer = done)), '{"say":[]}'])
  agent.idle()
  await said(lab, { id: 5, room: "r1", text: "what is the limit?" })
  await until(() => answer, "thinking")
  const before = agent.session
  lab.known.clear()
  agent.back()
  await until(() => agent.session && agent.session !== before, "a new session")
  answer!('{"say":[{"room":"r1","text":"25"}]}')
  await said(lab, { id: 5, room: "r1", text: "another question?" })
  await until(() => prompts.length === 2, "the new one is looked at, also with the old number")
  assert.equal(lab.of("/tools/hive_say").length, 0)
})

test("if its person cannot be told, the agent still gets it, and nobody waits", async () => {
  const lab = await server(), hive = new Hive({ url: lab.url, token: "hive_test" })
  after(() => hive.close())
  const quiet = { think: async () => '{"say":[],"tell":"the check is outdated"}', notify: () => Promise.reject(new Error("no")) }
  const agent = hive.agent("one", { project: "shop", kind: "test", quiet })
  agent.idle()
  await until(() => agent.session && lab.streams.size, "connected")
  lab.push({ type: "message", session: agent.session, id: 5, room: "r1", text: "the fee is 20", own: true })
  await until(() => seen(lab).includes(5), "read")
  assert.match(agent.step().join(), /the fee is 20/)
})

test("what the server has taken back while the helper was thinking does not come back", async () => {
  const lab = await server()
  lab.say = "NOT SENT: that room is closed, nobody is waiting for it any more."
  let drop = () => {}
  const { agent, said } = finished(lab.url, [async () => (drop(), await wait(100), '{"say":[{"room":"r4","text":"25"}]}')])
  drop = () => lab.push({ type: "drop", session: agent.session, ids: [5] })
  agent.idle()
  await said(lab, { id: 5, room: "r4", text: "[Hive, room r4] words of team D" })
  await until(() => seen(lab).includes(5), "read")
  assert.deepEqual(agent.step(), [])
})

test("a very long message is answered too, and does not stand in the way of others", async () => {
  const lab = await server()
  const { agent, said } = finished(lab.url, ['{"say":[]}'])
  agent.idle()
  await said(lab, { id: 1, room: "r1", text: "x".repeat(12_100) })
  await said(lab, { id: 2, room: "r2", text: "short question?" })
  await until(() => seen(lab).includes(1) && seen(lab).includes(2), "both read")
})

test("after its time nobody waits for an agent, and help for its own problem stays unread until it goes on", async (t) => {
  const lab = await server()
  const { agent, prompts, said } = finished(lab.url, ['{"say":[]}'])
  await until(() => agent.session, "joined")
  t.mock.timers.enable({ apis: ["Date"], now: Date.now() })
  agent.output(FAIL)
  agent.idle()
  t.mock.timers.tick(60 * 60_000)
  // A new server believes that it has just finished.
  const before = agent.session
  lab.known.clear()
  agent.back()
  await until(() => agent.session && agent.session !== before, "a new session")
  await said(lab, { id: 1, room: "r1", text: "question?" })
  await said(lab, { id: 2, room: "r2", text: "the rule is new", own: true })
  await until(() => seen(lab).includes(1), "nobody waits for it")
  await wait(200)
  assert.equal(prompts.length, 0)
  assert.ok(!seen(lab).includes(2), "the server keeps it, also if the program ends")
  assert.match(agent.step().join(), /the rule is new/)
})

test("the person goes on while the helper is speaking: nothing more is said or settled in its name", async () => {
  const lab = await server()
  lab.slow = 300
  const { agent, said } = finished(lab.url, ['{"say":[{"room":"r1","text":"one"},{"room":"r1","text":"two"}],"solved":[{"room":"r1","answer":"It is 20."}],"tell":""}'])
  agent.output(FAIL)
  agent.idle()
  await said(lab, { id: 6, room: "r1", text: "the fee is 20", own: true })
  await until(() => lab.of("/hive_say").length === 1, "the first words")
  agent.step()
  await wait(900)
  assert.deepEqual([lab.of("/hive_say").length, lab.of("/hive_solved").length], [1, 0])
})

test("a question that the helper could not answer any more is not lost", async () => {
  const lab = await server()
  lab.slow = 300
  const { agent, said } = finished(lab.url, ['{"say":[{"room":"r1","text":"one"},{"room":"r2","text":"two"}]}'])
  agent.idle()
  await said(lab, { id: 1, room: "r1", text: "first question?" })
  await said(lab, { id: 2, room: "r2", text: "second question?" })
  await until(() => lab.of("/hive_say").length === 1, "the first words")
  agent.step()
  await wait(600)
  const next = agent.step().join()
  assert.match(next, /second question/)
  assert.doesNotMatch(next, /first question/)
  assert.equal(lab.of("/hive_say").length, 1)
})

// ---- what happens while something else is on its way

const soon = <T,>(what: Promise<T>, ms: number) => Promise.race([what.then(() => "free"), wait(ms).then(() => "still waiting")])

test("a person who writes while a report is being announced does not wait for Hive", async () => {
  const lab = await server()
  lab.waits = 4000
  const { agent } = finished(lab.url, ['{"say":[]}'])
  await until(() => agent.session && lab.streams.size, "connected")
  const report = agent.report("The fee is wrong")
  // The request is on its way to the server.
  agent.release()
  assert.equal(await soon(report, 1500), "free")
})

test("the same with a server that does not answer", async () => {
  const lab = await server()
  const { agent } = finished(lab.url, ['{"say":[]}'])
  await until(() => agent.session && lab.streams.size, "connected")
  lab.hang = true
  const report = agent.report("The fee is wrong")
  await until(() => lab.of("/problems").length, "sent")
  agent.release()
  assert.equal(await soon(report, 3000), "free")
})

test("a correction that arrives while the helper is speaking counts too", async () => {
  const lab = await server()
  lab.slow = 300
  lab.drops = [6, 7]
  const { agent, told, said } = finished(lab.url, [
    '{"say":[{"room":"r1","text":"Thanks, then our check is outdated. Which page is it on?"}],"solved":[{"room":"r1","answer":"The fee is 20."}],"tell":"fee is 50: the check is outdated"}',
    '{"say":[],"solved":[],"tell":""}',
  ])
  agent.output(FAIL)
  agent.idle()
  await said(lab, { id: 6, room: "r1", text: "the fee is 20", own: true })
  await until(() => lab.of("/hive_say").length === 1, "the first words")
  await said(lab, { id: 7, room: "r1", text: "sorry, that was wrong: 50 is right", own: true })
  await wait(2500)
  const next = agent.step().join("\n")
  assert.deepEqual({ told: told.map((t) => t.about), settled: lab.of("/hive_solved").length, corrected: /sorry, that was wrong/.test(next + told.map((t) => t.text).join()) }, { told: [], settled: 0, corrected: true })
})

test("what an agent found out alone is kept for the next one, and its person sees nothing", async () => {
  const lab = await server()
  lab.unsettled = ["fee is 50", "logo"]
  const { agent, prompts, told } = finished(lab.url, ['{"solved":[{"room":"Fee is 50","answer":"The fee is 20 since May, seen in the price list."},{"room":"r9","answer":"Something else."}]}'])
  await until(() => agent.session, "joined")
  agent.step()
  agent.idle()
  const solved = await until(() => lab.of("/tools/hive_solved")[0], "kept")
  assert.deepEqual(solved.body, { room: "fee is 50", answer: "The fee is 20 since May, seen in the price list." })
  assert.match(prompts[0], /- fee is 50\n- logo/)
  assert.match(prompts[0], /empty list/)
  await wait(100)
  assert.deepEqual([lab.of("/tools/hive_solved").length, prompts.length, told.length], [1, 1, 0], "only its own checks, asked once")
  assert.match(agent.step().join(), /fee is 50.*The fee is 20 since May/s, "the agent knows what was said in its name")
})

test("an agent that does not know the cause yet is asked again only after it has gone on, and not for ever", async () => {
  const lab = await server()
  lab.unsettled = ["logo"]
  const { agent, prompts } = finished(lab.url, ['{"solved":[]}'])
  await until(() => agent.session, "joined")
  for (let i = 1; i <= 5; i++) {
    agent.step()
    agent.idle()
    agent.idle()
    await until(() => prompts.length >= Math.min(i, 3), `question ${i}`)
    await wait(i > 3 ? 1300 : 50)
  }
  assert.equal(prompts.length, 3)
  assert.equal(lab.of("/tools/hive_solved").length, 0)
})

test("colleagues come before what the agent found out alone, and a person who goes on ends it", async () => {
  const lab = await server()
  lab.unsettled = ["logo"]
  let release = (_: string) => {}
  const { agent, prompts, said } = finished(lab.url, ['{"say":[{"room":"r4","text":"25."}]}', () => new Promise<string>((done) => (release = done))])
  agent.step()
  agent.idle()
  await said(lab, { id: 5, room: "r4", text: "[Hive, room r4] C team: what is the limit?" })
  await until(() => prompts.length === 2, "both")
  assert.match(prompts[0], /what is the limit/)
  assert.match(prompts[1], /- logo/)
  agent.step()
  release('{"solved":[{"room":"logo","answer":"Too late."}]}')
  await wait(100)
  assert.equal(lab.of("/tools/hive_solved").length, 0)
})

test("a check called room something does not get the answer of another one", async () => {
  const lab = await server()
  lab.unsettled = ["price", "room price"]
  const { agent } = finished(lab.url, ['{"solved":[{"room":"room price","answer":"The tax was added in May."}]}'])
  await until(() => agent.session, "joined")
  agent.step()
  agent.idle()
  await until(() => lab.of("/tools/hive_solved").length, "kept")
  await wait(300)
  assert.deepEqual(lab.of("/tools/hive_solved").map((c) => c.body), [{ room: "room price", answer: "The tax was added in May." }])
})

test("a model that gives no usable answer, or a person who goes on, is not asked for ever", async () => {
  const lab = await server()
  lab.unsettled = ["logo"]
  const { agent, prompts } = finished(lab.url, ["I have nothing to add."])
  await until(() => agent.session, "joined")
  for (let i = 1; i <= 5; i++) {
    agent.step()
    agent.idle()
    await wait(1300)
  }
  assert.ok(prompts.length <= 3, `asked ${prompts.length} times`)
})

test("a person who always goes on quickly does not cost a call each time", async () => {
  const lab = await server()
  lab.unsettled = ["logo"]
  const { agent, prompts } = finished(lab.url, [() => new Promise<string>(() => {})])
  await until(() => agent.session, "joined")
  for (let i = 1; i <= 5; i++) {
    agent.step()
    agent.idle()
    await wait(1300)
  }
  assert.ok(prompts.length <= 3, `asked ${prompts.length} times`)
})

test("a colleague does not wait for what the agent found out alone", async () => {
  const lab = await server()
  lab.unsettled = ["logo"]
  const { agent, prompts, said } = finished(lab.url, [(p) => p.includes("- logo") ? new Promise<string>((r) => setTimeout(() => r('{"solved":[]}'), 20_000)) : '{"say":[{"room":"r4","text":"25."}]}'])
  await until(() => agent.session, "joined")
  agent.step()
  agent.idle()
  await until(() => prompts.length === 1, "asked about the logo")
  const started = Date.now()
  await said(lab, { id: 5, room: "r4", text: "[Hive, room r4] C team: what is the limit?" })
  while (!lab.of("/tools/hive_say").length && Date.now() - started < 40_000) await wait(50)
  assert.ok(Date.now() - started < 5000, `the colleague got the answer after ${Date.now() - started} ms`)
})

test("what is still open survives a restart of the server after the helper has settled something else", async () => {
  const lab = await server()
  lab.unsettled = ["logo"]
  const { agent } = finished(lab.url, ['{"solved":[{"room":"logo","answer":"Renamed."}]}'])
  await until(() => agent.session, "joined")
  agent.output(FAIL)
  agent.output(FAIL.replace("fee is 50", "logo").replace("received 20", "404"))
  await until(() => lab.of("/problems").length === 2, "both")
  agent.step()
  agent.idle()
  await until(() => lab.of("/tools/hive_solved").length, "kept")
  await wait(200)
  lab.known.clear()
  agent.step()
  await until(() => lab.of("/v1/sessions").length === 2, "back")
  await wait(200)
  assert.deepEqual(lab.of("/problems").slice(2).flatMap((c) => c.body.problems.map((p: any) => p.name)), ["fee is 50"])
})

test("a restart of the server while the model thinks files nothing", async () => {
  const lab = await server()
  lab.unsettled = ["logo"]
  let release = (_: string) => {}
  const { agent, prompts } = finished(lab.url, [() => new Promise<string>((r) => (release = r))])
  await until(() => agent.session && lab.streams.size, "joined")
  agent.step()
  agent.idle()
  await until(() => prompts.length, "asked")
  lab.known.clear()
  agent.back()
  await until(() => lab.of("/v1/sessions").length === 2, "back")
  await wait(100)
  release('{"solved":[{"room":"logo","answer":"Renamed."}]}')
  await wait(300)
  assert.equal(lab.of("/tools/hive_solved").length, 0)
})

test("after a call that fails the helper still answers", async () => {
  const lab = await server()
  lab.unsettled = ["logo"]
  const { agent, prompts, said } = finished(lab.url, [() => Promise.reject(new Error("aborted")), '{"say":[{"room":"r4","text":"25."}]}'])
  await until(() => agent.session, "joined")
  agent.step()
  for (let i = 0; i < 5; i++) agent.idle()
  await until(() => prompts.length === 1, "asked")
  await wait(2500)
  assert.equal(prompts.length, 1, "once, although idle came five times")
  await said(lab, { id: 5, room: "r4", text: "[Hive, room r4] C team: what is the limit?" })
  await until(() => lab.of("/tools/hive_say").length, "answered")
})

test("the list comes while the helper answers a colleague", async () => {
  const lab = await server()
  lab.unsettled = ["logo"]
  const { agent, prompts, said } = finished(lab.url, [(p) => new Promise<string>((r) => setTimeout(() => r(p.includes("- logo") ? '{"solved":[{"room":"logo","answer":"Renamed."}]}' : '{"say":[]}'), 300))])
  await until(() => agent.session, "joined")
  await said(lab, { id: 5, room: "r4", text: "[Hive, room r4] C team: what is the limit?" })
  await wait(100)
  agent.idle()
  await until(() => lab.of("/tools/hive_solved").length, "kept")
  assert.equal(prompts.length, 2)
})
