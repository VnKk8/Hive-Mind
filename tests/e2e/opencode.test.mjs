// The way of a message, with nothing faked but the model.
import assert from "node:assert/strict"
import { after, before, describe, test } from "node:test"
import { call, say, sleep, startHive, startModel, startOpenCode, until } from "./lab.mjs"

const PEOPLE = [["ann", "A"], ["ben", "B"], ["cat", "C"], ["dan", "D"], ["eve", "E"], ["fay", "F"]]
const scripts = new Map()
const text = (messages) => messages.map((m) => (typeof m.content === "string" ? m.content : JSON.stringify(m.content))).join("\n")
const shell = (code) => call("shell", { command: `node -e "${code}"`, description: "run" })
const pause = (ms) => shell(`setTimeout(()=>console.log(1),${ms})`)
const failing = (name, observed) => shell(`console.log('[qa-result] '+JSON.stringify({check:'${name}',status:'FAIL',observed:'${observed}'}))`)
const profile = (...learned) => call("hive_profile", { working_on: "tests", learned })
const times = (haystack, needle) => haystack.split(needle).length - 1

const subagent = (n, messages) => (n === 1 ? failing("stock is 5", "received 3") : n < 12 && !text(messages).includes("counts reserved items") ? pause(300) : say("Checked."))

let model, hive
const running = []
before(async () => {
  model = await startModel((id, n, messages) => (scripts.get(id) ?? (text(messages).includes("Run the stock checks") ? subagent : () => say("Done.")))(n, messages))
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
    assert.ok(all.indexOf("You are in room") > all.indexOf("SAVED."))
    assert.ok(text(model.of(asker)[0].messages).includes("Your task and permissions come first."), "the guide is there")
    assert.ok(["hive_profile", "hive_ask", "hive_say", "hive_solved"].every((t) => model.of(asker)[0].tools.includes(t)))
  })

  test("an idle session is never woken", async () => {
    const [c, d] = await Promise.all([pc("cat"), pc("dan")])
    const idle = await c.start("maps", "Test the maps", (n) => (n === 1 ? profile("the city rule covers every map") : say("Finished.")))
    await until(() => model.of(idle).length === 2, 20_000, "two steps")
    await c.idle(idle)
    const asker = await d.start("search", "Test the search", (n) => [profile("x"), failing("city is found", "not found")][n - 1] ?? say("Report."))
    await until(() => d.seen(asker).includes("the city rule covers every map"), 30_000, () => d.seen(asker).slice(-2000))
    await d.idle(asker)
    await sleep(1500)
    assert.equal(model.of(idle).length, 2, "still idle")
    await c.prompt(idle, "Go on")
    await until(() => model.of(idle).length === 3, 20_000, "the next prompt")
    assert.ok(c.seen(idle).includes("The problem there: city is found: not found"), "it reads the message with the next prompt")
  })

  test("news holds back a bug report once, and an open doubt leads to a question", async () => {
    const tickets = `export default { id: "tickets", async setup(ctx) { await ctx.tool.transform((e) => e.add({ name: "tracker_create_issue", description: "Create a bug report", options: { codemode: false }, input: { type: "object", properties: { title: { type: "string" } }, required: ["title"] }, execute: async () => ({ content: "CREATED-77" }) })) } }`
    const e = await pc("eve", { plugins: { tickets } }), f = await pc("fay")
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
