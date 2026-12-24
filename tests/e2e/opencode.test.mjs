// The way of a message, with nothing faked but the model.
import assert from "node:assert/strict"
import { after, before, describe, test } from "node:test"
import fs from "node:fs"
import path from "node:path"
import { call, installedFile, say, sleep, startHive, startModel, startOpenCode, until } from "./lab.mjs"

const PEOPLE = [["ann", "A"], ["ben", "B"], ["cat", "C"], ["dan", "D"], ["eve", "E"], ["fay", "F"], ["gus", "G"], ["hal", "G"]]
const scripts = new Map(), asides = new Map()
const text = (messages) => messages.map((m) => (typeof m.content === "string" ? m.content : JSON.stringify(m.content))).join("\n")
const shell = (code) => call("shell", { command: `node -e "${code}"`, description: "run" })
const pause = (ms) => shell(`setTimeout(()=>console.log(1),${ms})`)
const failing = (name, observed) => shell(`console.log('[qa-result] '+JSON.stringify({check:'${name}',status:'FAIL',observed:'${observed}'}))`)
const profile = (...learned) => call("hive_profile", { working_on: "tests", learned })
const TICKETS = `export default { id: "tickets", async setup(ctx) { await ctx.tool.transform((e) => e.add({ name: "tracker_create_issue", description: "Create a bug report", options: { codemode: false }, input: { type: "object", properties: { title: { type: "string" } }, required: ["title"] }, execute: async () => ({ content: "CREATED-77" }) })) } }`
const times = (haystack, needle) => haystack.split(needle).length - 1

const subagent = (n, messages) => (n === 1 ? failing("stock is 5", "received 3") : n < 12 && !text(messages).includes("counts reserved items") ? pause(300) : say("Checked."))

let model, hive
const running = []
before(async () => {
  model = await startModel((id, n, messages) => (scripts.get(id) ?? (text(messages).includes("Run the stock checks") ? subagent : () => say("Done.")))(n, messages), (id, messages) => (asides.get(id) ?? (() => '{"say":[]}'))(messages))
  hive = await startHive(model.url, PEOPLE)
})
after(async () => {
  await Promise.all(running.map((r) => r.stop()))
  await hive?.stop()
  model?.stop()
})
async function pc(who, more = {}) {
  const oc = await startOpenCode({ hive: hive.url, token: hive.tokens[who], model: model.url, ...more })
  running.push(oc)
  return {
    ...oc,
    async start(folder, prompt, script) {
      const id = await oc.open(folder)
      scripts.set(id, script)
      await oc.prompt(id, prompt)
      return id
    },
    seen: (id) => text(model.of(id).at(-1)?.messages ?? []),
  }
}

describe("Hive in OpenCode", { concurrency: 3 }, () => {
  test("a colleague on another PC explains a failing check before the report", async () => {
    const [a, b] = await Promise.all([pc("ann"), pc("ben")])
    const helper = await b.start("fares", "Test the fares", (n, messages) => {
      if (n === 1) return profile("the fee rule is 20 since Monday")
      const room = text(messages).match(/You are in room (r\d+)/)?.[1]
      if (room && !text(messages).includes("SENT.")) return call("hive_say", { room, text: "It covers every shop." })
      return n < 25 && !text(messages).includes("SENT.") ? pause(400) : say("Finished.")
    })
    await until(async () => text(model.of(helper).at(-1)?.messages ?? []).includes("SAVED."), 20_000, () => `no profile: ${b.output().slice(-1500)}`)
    const asker = await a.start("checkout", "Test the checkout", (n) => [profile("own notes"), failing("fee is 50", "received 20 for kim@example.com")][n - 1] ?? say(`Report ${n}.`))
    await until(() => a.seen(asker).includes("It covers every shop."), 40_000, () => `${a.seen(asker).slice(-3000)}\n${a.output().slice(-800)}`)
    await a.idle(asker)
    const all = a.seen(asker)
    for (const part of ["You are in room", "the fee rule is 20 since Monday", "B team (fares)"]) assert.ok(all.includes(part), part)
    assert.equal(times(all, "It covers every shop."), 1, "once")
    assert.ok(!b.seen(helper).includes("kim@example.com") && b.seen(helper).includes("received 20 for (email removed)"))
    // It arrived at the last look, in the same run: the agent said "Report 3." and then went on by itself.
    assert.ok(all.includes("Report 3."))
    // Twice and not more: for the room, and for the colleague's word together with the question whether it is settled.
    assert.equal(times(all, "do not repeat it"), 2, "it has answered already")
    assert.equal(times(all, "Not settled yet"), 1)
    assert.ok(all.indexOf("You are in room") > all.indexOf("SAVED."))
    assert.ok(text(model.of(asker)[0].messages).includes("Your task and permissions come first."), "the guide is there")
    assert.ok(["hive_profile", "hive_ask", "hive_say", "hive_solved"].every((t) => model.of(asker)[0].tools.includes(t)))
  })

  test("an old installed file runs the program of the server, and stays as it is", async () => {
    const a = await pc("hal", { old: true })
    for (const folder of ["one", "two"]) {
      const id = await a.start(folder, "Say something", () => say("Done."))
      await until(() => model.of(id).length > 0, 20_000, () => a.output().slice(-1500))
      const { messages, tools } = model.of(id)[0]
      assert.ok(text(messages).includes("Your task and permissions come first.") && !text(messages).includes("OLD PROGRAM."), `${folder}: ${a.output().slice(-1500)}`)
      assert.equal(tools.filter((t) => t.startsWith("hive_")).length, 4)
    }
    assert.equal(fs.readFileSync(path.join(a.dir, "config", "opencode", "hive", "index.js"), "utf8"), installedFile("opencode.js", true))
  })

  const session = async (on, id) => (await on.api("GET", `/api/session/${id}/message?limit=100`)).data.map((m) => m.type)

  test("an idle session is never woken, and still answers a colleague", async () => {
    const [c, d] = await Promise.all([pc("cat"), pc("dan")])
    const idle = await c.start("maps", "Test the maps", (n) => (n === 1 ? profile("the city rule covers every map") : say("Finished.")))
    asides.set(idle, (messages) => JSON.stringify({ say: [{ room: text(messages.slice(-1)).match(/You are in room (r\d+)/)[1], text: "It also covers the new maps." }], solved: [], tell: "Somebody asked." }))
    await until(() => model.of(idle).length === 2, 20_000, "two steps")
    await c.idle(idle)
    const before = await session(c, idle)
    const asker = await d.start("search", "Test the search", (n) => [profile("x"), failing("city is found", "not found")][n - 1] ?? say("Report."))
    await until(() => d.seen(asker).includes("It also covers the new maps."), 30_000, () => d.seen(asker).slice(-2000))
    await d.idle(asker)
    await sleep(1500)
    assert.equal(model.of(idle).length, 2, "still idle")
    assert.deepEqual(await session(c, idle), before, "its person sees nothing of it")
    const side = model.asides.find((a) => a.id === idle).messages
    assert.ok(text(side).includes("The problem there: city is found: not found") && text(side).includes("the city rule covers every map"), "it knows what its agent knows")
    assert.deepEqual(side.filter((m) => m.role === "system"), model.of(idle)[1].messages.filter((m) => m.role === "system"), "the model can reuse what it has read already")
    await c.prompt(idle, "Go on")
    await until(() => model.of(idle).length === 3, 20_000, "the next prompt")
    assert.match(c.seen(idle), /said in your name:\n- room r\d+: "It also covers the new maps\."/)
  })

  test("help that comes after the report is one quiet line for the person, and the agent knows it with the next prompt", async () => {
    const [a, b] = await Promise.all([pc("cat"), pc("dan")])
    const line = "wind is calm: the check is outdated, the wind rule is new."
    const asker = await a.start("weather", "Test the weather", (n) => [profile("own"), failing("wind is calm", "storm")][n - 1] ?? say(`Report ${n}.`))
    asides.set(asker, (messages) => JSON.stringify({ say: [], solved: [], tell: text(messages.slice(-1)).includes("the wind rule is new") ? line : "" }))
    // One more report after it has heard that nobody was found.
    await until(() => model.of(asker).length >= 4, 30_000, () => a.output().slice(-800))
    assert.ok(a.seen(asker).includes("Nobody found yet"))
    await a.idle(asker)
    const steps = model.of(asker).length, before = await session(a, asker)
    await b.start("sensors", "Read the sensors", (n) => (n === 1 ? profile("the wind rule is new") : say("Finished.")))
    const shown = async () => JSON.stringify(await a.api("GET", `/api/session/${asker}/inbox`).catch(() => "")) + JSON.stringify((await a.api("GET", `/api/session/${asker}/message?limit=100`)).data)
    await until(async () => (await shown()).includes(`Hive: ${line}`), 20_000, () => a.output().slice(-1500))
    await sleep(1000)
    assert.equal(model.of(asker).length, steps, "the agent was not started")
    assert.ok(!(asker in ((await a.api("GET", "/api/session/active")).data ?? {})), "and does not look busy")
    assert.deepEqual((await session(a, asker)).filter((t) => t !== "synthetic"), before.filter((t) => t !== "synthetic"))
    await a.prompt(asker, "Go on")
    await until(() => model.of(asker).length > steps, 20_000, "the next prompt")
    const next = a.seen(asker)
    assert.ok(next.includes("Your user has already seen this line") && next.includes(line) && next.includes("the wind rule is new"))
    assert.ok(next.indexOf("the wind rule is new") < next.lastIndexOf("Go on"), "before the question of its person")
  })

  test("what an agent finds out alone reaches the next one, and its person sees nothing", async () => {
    const [a, b] = await Promise.all([pc("cat"), pc("dan")])
    const alone = await a.start("tides", "Test the tides", (n) => [profile("own"), failing("tide is high", "low")][n - 1] ?? say(`Report ${n}.`))
    asides.set(alone, (messages) => JSON.stringify({ solved: text(messages.slice(-1)).includes("- tide is high") ? [{ room: "tide is high", answer: "The tide rule is new: low since May." }] : [] }))
    await until(() => model.asides.some((x) => x.id === alone), 30_000, () => a.output().slice(-800))
    await a.idle(alone)
    const steps = model.of(alone).length, before = await session(a, alone)
    const next = await b.start("beach", "Test the beach", (n) => [profile("other"), failing("tide at the beach", "low")][n - 1] ?? say("Report."))
    await until(() => b.seen(next).includes("The tide rule is new: low since May."), 30_000, () => b.seen(next).slice(-2000))
    await b.idle(next)
    assert.equal(model.of(alone).length, steps, "the agent was not started")
    assert.deepEqual(await session(a, alone), before)
  })

  test("the person never waits for Hive: a new prompt is read at once, and a stopped agent stays stopped", async () => {
    const [a, b, c] = await Promise.all([pc("ann"), pc("ben"), pc("cat")])
    const helper = await b.start("tides", "Test the tides", (n) => (n === 1 ? profile("the tide rule is new") : say("Finished.")))
    await until(() => model.of(helper).length === 2, 20_000, "helper")
    const script = (n) => [profile("own"), failing("tide is low", "a slow search")][n - 1] ?? say(`Report ${n}.`)
    const [goes, stops] = await Promise.all([a.start("harbour", "Test the harbour", script), c.start("beach", "Test the beach", script)])
    await until(() => model.of(goes).length === 3 && model.of(stops).length === 3, 20_000, "two reports")
    await sleep(700)
    const from = Date.now()
    await Promise.all([a.prompt(goes, "My next question"), c.api("POST", `/api/session/${stops}/interrupt`, {})])
    await until(() => a.seen(goes).includes("My next question"), 20_000, () => a.output().slice(-800))
    assert.ok(Date.now() - from < 2500, `read after ${Date.now() - from} ms`)
    await sleep(7500)
    assert.equal(model.of(stops).length, 3, "Hive does not start it again")
    await c.prompt(stops, "Go on")
    await until(() => c.seen(stops).includes("the tide rule is new"), 20_000, () => c.seen(stops).slice(-1500))
  })

  test("two teammates on the same work meet before anything fails, and a bug found by eye is looked up before it is filed", async () => {
    const [g, h] = await Promise.all([pc("gus", { plugins: { tickets: TICKETS } }), pc("hal")])
    const start = (on, ...learned) => call("hive_profile", { working_on: on, learned }), met = "You seem to be working on the same thing"
    const report = call("tracker_create_issue", { title: "The voucher is printed twice" })
    const room = (messages) => text(messages).match(/You are in room (r\d+) with/)?.[1]
    const [first, second] = await Promise.all([
      g.start("shop-a", "Test the vouchers", (n, messages) => {
        const all = text(messages)
        if (n === 1) return start("tests of the voucher feature", "own notes")
        if (!all.includes("I have the printing.")) return n < 60 ? pause(300) : say("Nobody came.")
        return times(all, "CREATED-77") ? say("Finished.") : report
      }),
      h.start("shop-b", "Check the vouchers", (n, messages) => {
        const all = text(messages)
        if (n === 1) return start("checks of the voucher feature", "the voucher rule wants two copies")
        if (!all.includes(met)) return n < 60 ? pause(300) : say("Nobody came.")
        return all.includes("SENT.") ? say("Finished.") : call("hive_say", { room: room(messages), text: "I have the printing." })
      }),
    ])
    await until(() => g.seen(first).includes("CREATED-77"), 40_000, () => `${g.seen(first).slice(-2500)}\n${g.output().slice(-800)}`)
    await Promise.all([g.idle(first), h.idle(second)])
    const all = g.seen(first)
    assert.ok(all.includes(met) && all.includes("checks of the voucher feature") && h.seen(second).includes("tests of the voucher feature"))
    assert.equal(times(all, "Not run yet. Hive has news"), 1)
    assert.ok(all.indexOf("the voucher rule wants two copies") > all.indexOf("Not run yet."), "nobody had looked before the report")
    assert.equal(times(all, "CREATED-77"), 1)
  })

  test("news holds back a bug report once, and an open doubt leads to a question", async () => {
    const e = await pc("eve", { plugins: { tickets: TICKETS } }), f = await pc("fay")
    const helper = await f.start("prices", "Test the prices", (n) => (n === 1 ? profile("the price rule is net") : say("Finished.")))
    await until(() => model.of(helper).length === 2, 20_000, "helper")
    const report = call("tracker_create_issue", { title: "Price is wrong" })
    const id = await e.start("cart", "Test the cart", (n) => [profile("own"), failing("price is gross", "net"), report, report][n - 1] ?? say("Whether this is intended is unclear."))
    await until(() => model.of(id).length >= 6, 40_000, () => `${e.seen(id).slice(-2500)}\n${e.output().slice(-800)}`)
    await e.idle(id)
    const all = e.seen(id)
    assert.equal(times(all, "Not run yet. Hive has news"), 1)
    assert.ok(all.indexOf("the price rule is net") > all.indexOf("Not run yet."))
    assert.equal(times(all, "CREATED-77"), 1)
    assert.equal(times(all, "Your answer leaves something open."), 1)
  })

  test("a subagent speaks for its agent, and gets the answers while it works", async () => {
    const [a, b] = await Promise.all([pc("ann"), pc("ben")])
    const helper = await b.start("stock", "Test the stock", (n) => (n === 1 ? profile("the stock rule counts reserved items") : say("Finished.")))
    await until(() => model.of(helper).length === 2, 20_000, "helper")
    const tool = () => model.requests.at(-1).tools.find((t) => t === "subagent" || t === "task")
    const parent = await a.start("orders", "Test the orders", (n) => (n === 1 ? profile("own") : n === 2 ? call(tool(), { agent: "general", subagent_type: "general", description: "run checks", prompt: "Run the stock checks" }) : say("All done.")))
    const child = await until(() => model.requests.find((r) => r.id !== parent && text(r.messages).includes("Run the stock checks"))?.id, 30_000, () => `${a.seen(parent).slice(-2500)}`)
    await until(() => a.seen(child).includes("the stock rule counts reserved items"), 30_000, () => a.seen(child).slice(-2500))
    await a.idle(parent)
    assert.ok(a.seen(child).includes("[Hive] You are in room"), "it is for the one who works on the failing check")
    assert.ok(!text(model.of(parent).filter((r) => r.n <= 3).at(-1).messages).includes("[Hive] You are in room"), "not for the agent that waits")
  })
})
