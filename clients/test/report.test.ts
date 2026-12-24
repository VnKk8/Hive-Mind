// What the report of a finished agent says is kept for the next one.
import assert from "node:assert/strict"
import { test } from "node:test"
import { FAIL, finished, server, until, wait } from "./server.ts"

test("what an agent found out alone is kept for the next one, and its person sees nothing", async () => {
  const lab = await server()
  lab.unsettled = ["fee is 50", "logo"]
  const { agent, prompts, told } = finished(lab.url, ['{"solved":[{"room":"Fee is 50","answer":"The fee is 20 since May, seen in the price list."},{"room":"r9","answer":"Something else."}]}'])
  await until(() => agent.session, "joined")
  agent.step()
  agent.idle()
  const solved = await until(() => lab.of("/tools/hive_solved")[0], "kept")
  assert.deepEqual(solved.body, { room: "fee is 50", answer: "The fee is 20 since May, seen in the price list.", report: true })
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
  assert.deepEqual(lab.of("/tools/hive_solved").map((c) => c.body), [{ room: "room price", answer: "The tax was added in May.", report: true }])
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

test("what the report said about a check does not close it: after a restart of the server it is there again", async () => {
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
  assert.deepEqual(lab.of("/problems").slice(2).flatMap((c) => c.body.problems.map((p: any) => p.name)), ["fee is 50", "logo"])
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

test("an answer about a check that was not asked for goes to no other one", async () => {
  const lab = await server()
  lab.unsettled = ["price"]
  const { agent } = finished(lab.url, ['{"solved":[{"room":"room price","answer":"The tax was added in May."}]}'])
  await until(() => agent.session, "joined")
  agent.step()
  agent.idle()
  await wait(1800)
  assert.deepEqual(lab.of("/tools/hive_solved").map((c) => c.body), [])
})

test("every open check is asked about", async () => {
  const lab = await server()
  lab.unsettled = ["one", "two", "three", "four", "five", "six", "seven"]
  const { agent, prompts } = finished(lab.url, ['{"solved":[]}'])
  await until(() => agent.session, "joined")
  agent.step()
  agent.idle()
  await wait(4500)
  assert.match(prompts.join("\n"), /- seven/, `asked ${prompts.length} times`)
})

test("colleagues who write do not end it for good", async () => {
  const lab = await server()
  lab.unsettled = ["logo"]
  const { agent, prompts, said } = finished(lab.url, [(p) => p.includes("- logo") ? new Promise<string>((r) => setTimeout(() => r('{"solved":[{"room":"logo","answer":"Renamed."}]}'), 600)) : '{"say":[]}'])
  await until(() => agent.session, "joined")
  agent.step()
  agent.idle()
  for (let i = 1; i <= 3; i++) {
    await until(() => prompts.filter((p) => p.includes("- logo")).length === i, `asked ${i}`)
    await said(lab, { id: 10 + i, room: "r4", text: `[Hive, room r4] C team: message ${i}` })
  }
  await wait(4000)
  agent.step()
  agent.idle()
  await wait(3000)
  assert.equal(lab.of("/tools/hive_solved").length, 1, `asked ${prompts.filter((p) => p.includes("- logo")).length} times about the logo, ${prompts.length} requests`)
})

test("a check that was settled by its room does not make the client forget the others", async () => {
  const lab = await server()
  const { agent } = finished(lab.url, ['{"solved":[]}'])
  await until(() => agent.session, "joined")
  agent.output(FAIL)
  agent.output(FAIL.replace("fee is 50", "logo").replace("received 20", "404"))
  await until(() => lab.of("/problems").length === 2, "both")
  await agent.tool("hive_solved", { room: "r1", answer: "logo: renamed on purpose." })
  lab.known.clear()
  agent.step()
  await until(() => lab.of("/v1/sessions").length === 2, "back")
  await wait(200)
  assert.deepEqual(lab.of("/problems").slice(2).flatMap((c) => c.body.problems.map((p: any) => p.name)), ["fee is 50"])
})

test("a check that late help has just settled is not asked about again", async () => {
  const lab = await server()
  lab.unsettled = ["fee is 50"]
  const { agent, prompts, said } = finished(lab.url, [(p) => p.includes("Colleagues have written") ? '{"say":[],"solved":[{"room":"r1","answer":"The fee is 20 since May."}],"tell":""}' : '{"solved":[]}'])
  await until(() => agent.session && lab.streams.size, "joined")
  agent.output(FAIL)
  agent.step()
  agent.idle()
  await said(lab, { id: 6, room: "r1", text: "[Hive, room r1] B team: the fee is 20 since May", own: true })
  await until(() => lab.of("/tools/hive_solved").length, "settled")
  await wait(2500)
  assert.equal(prompts.length, 1, `${prompts.length} requests`)
})

test("every verdict of the answer is kept, not only the first five", async () => {
  const lab = await server()
  const names = ["one", "two", "three", "four", "five", "six", "seven", "eight"]
  lab.unsettled = names
  const { agent, prompts } = finished(lab.url, [JSON.stringify({ solved: names.map((room) => ({ room, answer: `A defect: ${room} is wrong.` })) })])
  await until(() => agent.session, "joined")
  agent.step()
  agent.idle()
  await until(() => lab.of("/tools/hive_solved").length >= 5, "kept")
  await wait(1000)
  assert.deepEqual([lab.of("/tools/hive_solved").map((c) => c.body.room), prompts.length], [names, 1])
})

test("late help about the one check that is still open is kept, also if the answer names a settled one", async () => {
  const lab = await server()
  const { agent, said } = finished(lab.url, ['{"solved":[{"room":"r1","answer":"In Varna the fee is 20 because of the harbour."}]}'])
  await until(() => agent.session, "joined")
  agent.step()
  agent.output(FAIL)
  agent.idle()
  lab.unclear = "r1"
  await said(lab, { id: 5, room: "r1", own: true, text: "[Hive, room r1] B team: In Varna the fee is 20 because of the harbour." })
  await until(() => lab.of("/tools/hive_solved").length === 2, "sent again")
  assert.deepEqual(lab.of("/tools/hive_solved")[1].body, { room: "fee is 50", answer: "In Varna the fee is 20 because of the harbour." })
})
