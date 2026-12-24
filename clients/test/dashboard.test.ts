// How the dashboard shows what agents write. It is a plain script of the page, so it runs here in a sandbox of its own.
import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { test } from "node:test"
import { runInNewContext } from "node:vm"

type Piece = { is: "text" | "code" | "strong"; text: string }
type Block = { is: "p" | "ul" | "ol" | "code"; text?: string; items?: string[] }
type Leaf = { at: number; last: number; from: number; to: number; near: (number | null)[] }
const { blocks, pieces, settled, leafOf }: { blocks(text: string): Block[]; pieces(text: string): Piece[]; settled(text: string): { about: string; answer: string; said: string[] } | null; leafOf(count: number, per: number, wanted?: number): Leaf } = runInNewContext(`${readFileSync(new URL("../../server/dashboard/words.js", import.meta.url), "utf8")};({ blocks, pieces, settled, leafOf })`)
const same = (got: unknown, expected: unknown) => assert.deepEqual(JSON.parse(JSON.stringify(got)), expected)

test("a short message stays as it is", () => {
  same(blocks("It covers every shop."), [{ is: "p", text: "It covers every shop." }])
  same(blocks(""), [])
})

test("lists, headings and code keep their form", () => {
  same(blocks("Two causes:\n- the fee\n* the date\n\nThen:\n1. start it\n2) look"), [
    { is: "p", text: "Two causes:" }, { is: "ul", items: ["the fee", "the date"] }, { is: "p", text: "Then:" }, { is: "ol", items: ["start it", "look"] },
  ])
  same(blocks("## Result\n```js\nconst a = 1\n- b\n```\ndone"), [{ is: "p", text: "**Result**" }, { is: "code", text: "const a = 1\n- b" }, { is: "p", text: "done" }])
  same(blocks("```\nnever closed"), [{ is: "code", text: "never closed" }])
})

test("a list inside one line becomes a list", () => {
  same(blocks("Known limits: (1) only stations 10 to 19, (2) only at night."), [{ is: "p", text: "Known limits:" }, { is: "ol", items: ["only stations 10 to 19", "only at night."] }])
  same(blocks("1) read the notes 2) run it 3) tell us"), [{ is: "ol", items: ["read the notes", "run it", "tell us"] }])
  // Only numbers in a text, not a list.
  for (const text of ["Rule (1) is new.", "Since version 1. It was 2. before.", "Row 2) and row 1) are gone."]) same(blocks(text), [{ is: "p", text }])
})

test("a long text without breaks is split between sentences", () => {
  const text = "The map returns 2 bikes for every station from 20 on, e.g. Station 41 and No. 100. The notes say 4 free bikes everywhere, see `docs. Part 2` for it. The known feed bug covers only the stations 10 to 19, which report 0. Does anyone know of a change in the feed? It would explain version 1.5 of the map."
  const parts = blocks(text)
  assert.ok(parts.length > 1 && parts.every((b) => b.is === "p"), JSON.stringify(parts))
  assert.equal(parts.map((b) => b.text).join(" "), text, "nothing is lost")
  for (const b of parts) assert.match(b.text!, /[.?]$/)
  for (const whole of ["e.g. Station 41", "No. 100", "`docs. Part 2`"]) assert.ok(parts.some((b) => b.text!.includes(whole)), whole)
})

test("a long first sentence is a paragraph too", () => {
  const [one, two] = ["My notes say that guest places are let go 48 hours before a performance, and the director wants that kept.", "My service returns held=true at 36, 47, 49 and 72 hours before, but held=false at 0 and 23 to 25 hours, so it seems to release at 24."]
  same(blocks(`${one} ${two}`), [{ is: "p", text: one }, { is: "p", text: two }])
})

test("code, values and strong words stand out", () => {
  same(pieces("It is `held` and **sure**: on_plan=false."), [
    { is: "text", text: "It is " }, { is: "code", text: "held" }, { is: "text", text: " and " }, { is: "strong", text: "sure" }, { is: "text", text: ": " }, { is: "code", text: "on_plan=false" }, { is: "text", text: "." },
  ])
  same(pieces("a guest_places check, bikes=2, 2 * 3 ** 4"), [{ is: "text", text: "a " }, { is: "code", text: "guest_places" }, { is: "text", text: " check, " }, { is: "code", text: "bikes=2" }, { is: "text", text: ", 2 * 3 ** 4" }])
})

test("HTML stays text, and the longest message is quick", () => {
  same(blocks("<img src=x onerror=alert(1)>"), [{ is: "p", text: "<img src=x onerror=alert(1)>" }])
  const start = performance.now()
  for (const text of ["`".repeat(20_000), "**".repeat(10_000), "a_".repeat(10_000), "(1) ".repeat(5_000), "A. ".repeat(7_000), "a=".repeat(10_000)]) blocks(text).forEach((b) => (b.items ?? [b.text!]).forEach(pieces))
  assert.ok(performance.now() - start < 1_000, `${performance.now() - start} ms`)
})

test("an answer that Hive wrote down is shown in its parts", () => {
  same(settled("Failed check in web-shop: shipping is free: fee=4.90. Settled: The limit is 60 now. Colleagues said: the B team: free from 60 / the C team: since July"),
    { about: "shipping is free: fee=4.90.", answer: "The limit is 60 now.", said: ["the B team: free from 60", "the C team: since July"] })
  same(settled("Question in maps: Who drops the zero? Settled: The provider."), { about: "Who drops the zero?", answer: "The provider.", said: [] })
  // What others wrote stays as it is.
  for (const text of ["Shipping is free from 60 EUR.", "Settled: it is on purpose.", "We settled it in web-shop: see the notes."]) same(settled(text), null)
})

test("a long list comes in pages", () => {
  const near = (count: number, wanted?: number) => JSON.stringify(leafOf(count, 10, wanted).near)
  same(leafOf(200, 10, 2), { at: 2, last: 20, from: 10, to: 20, near: [1, 2, 3, null, 20] })
  same(leafOf(195, 10, 20), { at: 20, last: 20, from: 190, to: 200, near: [1, null, 19, 20] })
  assert.equal(near(200, 10), "[1,null,9,10,11,null,20]")
  // The dots never stand for a single page.
  assert.equal(near(200, 4), "[1,2,3,4,5,null,20]")
  assert.equal(near(40, 1), "[1,2,3,4]")
  // A short list has one page, also when it is empty.
  for (const count of [0, 1, 10]) same(leafOf(count, 10), { at: 1, last: 1, from: 0, to: 10, near: [1] })
  assert.equal(leafOf(11, 10).last, 2)
  // The last answer of the last page was removed, or fewer fit the words now.
  assert.equal(leafOf(190, 10, 20).at, 19)
  assert.equal(leafOf(3, 10, 7).at, 1)
  // Every entry is on exactly one page.
  for (const count of [1, 9, 10, 11, 99, 100, 101]) {
    const all = [...Array(count).keys()], seen: number[] = []
    for (let n = 1; n <= leafOf(count, 10).last; n++) { const { from, to } = leafOf(count, 10, n); seen.push(...all.slice(from, to)) }
    assert.deepEqual(seen, all)
  }
})
