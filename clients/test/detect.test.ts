import { test } from "node:test"
import assert from "node:assert/strict"
import { readFileSync, readdirSync } from "node:fs"
import { findFailures, groupFailures } from "../core/detect.ts"

const folder = new URL("./fixtures/", import.meta.url)
const fixture = (file: string) => readFileSync(new URL(file, folder), "utf8")

// for every failure in order: its name, then what its text must contain (expected and received value)
type Expected = [name: string, ...values: string[]][]

const card: Expected[number] = ["checkout > pays with an expired card", "200", "402"]
const cartTotal: Expected[number] = ["checkout > shows the cart total", "39.90 EUR", "41.90 EUR"]
const coupon: Expected[number] = ["checkout > coupons > applies SAVE10", "80", "90"]
const order: Expected[number] = ["checkout > creates the order", "inventory service answered 503"]
const vatDE: Expected[number] = ["checkout > charges VAT for DE", "19", "18"]
const vatFR: Expected[number] = ["checkout > charges VAT for FR", "20", "18"]

const go: Expected = [
  ["TestCheckout > pays with an expired card", "402", "200"],
  ["TestCheckout > shows the cart total", "39.90 EUR", "41.90 EUR", "the total of the cart"],
  ["TestCheckout > coupons > applies SAVE10", "80", "90"],
  ["TestChargesVat > DE", "18", "19"],
  ["TestChargesVat > FR", "18", "20"],
  ["TestCreatesTheOrder", "inventory service answered 503"],
]
const xunit: Expected = [
  ["CheckoutTests > CreatesTheOrder", "inventory service answered 503"],
  ['CheckoutTests > ChargesVat(country: "DE", vat: 19)', "Expected: 19", "Actual: 18"],
  ["CheckoutTests > PaysWithAnExpiredCard", "Expected: 200", "Actual: 402"],
  ["CheckoutTests > ShowsTheCartTotal", "39.90 EUR", "41.90 EUR"],
]
const robot = (long: string): Expected => [
  ["Pays With An Expired Card", "402", "200"],
  ["Shows The Cart Total", "39.90 EUR", "41.90 EUR"],
  ["Creates The Order", "inventory service answered 503"],
  ["Sums The Invoice", "12", "10", "draft", "sent"],
  [long, "too long"],
  ["Loads Orders", "Parent suite setup failed", "port 5432"],
  ["Deletes Orders", "Parent suite setup failed", "port 5432"],
]

const cases: Record<string, Expected> = {
  "playwright-list.txt": [card, ["checkout > reserves stock", "Test timeout of 300ms exceeded"], ["lists products", "> 5", "3"]],
  "playwright-line.txt": [cartTotal, coupon, order, ["checkout > sums the invoice", "10", "12", "sent", "draft"]],
  // "confirms by mail" passed on its retry
  "playwright-flaky.txt": [vatDE, ["checkout > has a delivery date", '"tue"', '["mon"]']],
  "vitest-assert.txt": [card, cartTotal, coupon, ["checkout > reserves stock", "timed out in 100ms"], order],
  "vitest-retry.txt": [
    ["checkout > sums the invoice", "10", "12", "sent", "draft"],
    ["checkout > confirms by mail", "mail was queued", "1 to be 9"],
    ["lists products", "3 to be greater than 5"],
  ],
  "jest-assert.txt": [card, cartTotal, coupon, ["checkout > reserves stock", "Exceeded timeout of 100 ms"]],
  "jest-retry.txt": [
    order,
    ["checkout > sums the invoice", "10", "12"],
    vatDE,
    vatFR,
    ["lists products", "> 5", "3"],
    ["mail > confirms by mail", "9", "3"],
  ],
  "mocha-assert.txt": [
    ["lists products", "more than 5", "got 3"],
    card,
    cartTotal,
    ["checkout > reserves stock", "Timeout of 100ms exceeded"],
    coupon,
  ],
  "mocha-retry.txt": [order, vatDE, vatFR, ["checkout > confirms by mail", "mail was queued", "3 !== 9"]],
  "cypress.txt": [
    card,
    ["checkout > shows the pay button", "[data-test=pay]"],
    order,
    ["checkout > coupons > applies SAVE10", "80.00", "90.00"],
    ['orders > "before all" hook for "loads orders"', "database refused connection on port 5432"],
  ],
  "cucumber.txt": [
    ["pays with an expired card", "200", "402"],
    ["shows the cart total", "-39.90 EUR", "+41.90 EUR"],
    ["creates the order", "inventory service answered 503"],
    ["charges VAT", "19", "18"],
    ["charges VAT", "20", "18"],
  ],
  "pytest.txt": [
    ["test_loads_orders", "database refused connection on port 5432"],
    ["test_lists_products", "3 > 5"],
    ["TestCheckout > test_pays_with_an_expired_card", "402 == 200"],
    ["TestCheckout > test_shows_the_cart_total", "39.90 EUR", "41.90 EUR"],
    ["TestCheckout > test_applies_coupon", "'total': 80", "'total': 90"],
  ],
  "pytest-quiet.txt": [
    ["test_loads_orders", "port 5432"],
    ["TestCheckout > test_creates_the_order", "inventory service answered 503"],
    ["TestCheckout > test_charges_vat[DE-19]", "18 == 19"],
    ["TestCheckout > test_charges_vat[FR-20]", "18 == 20"],
    ["TestCheckout > test_confirms_by_mail", "mail was queued", "0 == 1"],
  ],
  "unittest.txt": [
    ["CheckoutTest > test_creates_the_order", "inventory service answered 503"],
    ["CheckoutTest > test_applies_coupon", "80", "90"],
    ["CheckoutTest > test_charges_vat (country='DE')", "18 != 19"],
    ["CheckoutTest > test_charges_vat (country='FR')", "18 != 20"],
    ["CheckoutTest > test_pays_with_an_expired_card", "402 != 200"],
    ["CheckoutTest > test_shows_the_cart_total", "39.90 EUR", "41.90 EUR"],
  ],
  // AssertJ and REST-assured start their message with an empty line
  "maven.txt": [
    ["ApiTest > paysOverTheApi", "<200>", "<402>"],
    ["ApiTest > returnsTheTotal", "JSON path total", "<80>", "<90>"],
    ["CheckoutTest > Coupons > appliesSave10", "<80>", "<90>"],
    ["CheckoutTest > listsProducts", "size: 5 but was: 2", '["tea", "cup"]'],
    ["CheckoutTest > checksEverything", "<10>", "<12>", "<sent>", "<draft>"],
    ["CheckoutTest > describesTheTotal", "[the total of the cart]", "39.90 EUR", "41.90 EUR"],
    ["CheckoutTest > showsTheCartTotal", "39.90 EUR", "41.90 EUR"],
    ["CheckoutTest > createsTheOrder", "inventory service answered 503"],
    ["CheckoutTest > chargesVat[1]", "<19>", "<18>"],
    ["CheckoutTest > chargesVat[2]", "<20>", "<18>"],
    ["CheckoutTest > paysWithAnExpiredCard", "<200>", "<402>"],
    ["CheckoutTest > wrapsTheCause", "order failed", "(caused by java.lang.IllegalStateException: inventory service answered 503)"],
  ],
  // Surefire 2, written from its source: it needs an old Maven
  "maven-legacy.txt": [
    ["CheckoutTest > paysWithAnExpiredCard", "<200>", "<402>"],
    ["CheckoutTest > createsTheOrder", "inventory service answered 503"],
    ["LegacyCartTest > showsTheCartTotal", "[39].90", "[41].90"],
  ],
  // Gradle's default format has no message
  "gradle.txt": [
    ["CheckoutTest > listsProducts", "java.lang.AssertionError"],
    ["CheckoutTest > checksEverything", "MultiCause"],
    ["CheckoutTest > describesTheTotal"],
    ["CheckoutTest > showsTheCartTotal"],
    ["CheckoutTest > createsTheOrder", "java.lang.IllegalStateException"],
    ["CheckoutTest > chargesVat(String, int) > [1] DE, 19"],
    ["CheckoutTest > chargesVat(String, int) > [2] FR, 20"],
    ["CheckoutTest > paysWithAnExpiredCard"],
    ["CheckoutTest > wrapsTheCause", "java.lang.RuntimeException (caused by java.lang.IllegalStateException)"],
    ["CheckoutTest > Coupons > applies SAVE10"],
  ],
  // exceptionFormat = 'full'
  "gradle-full.txt": [
    ["CheckoutTest > listsProducts", "size: 5 but was: 2", '["tea", "cup"]'],
    ["CheckoutTest > checksEverything", "<10>", "<12>", "<sent>", "<draft>"],
    ["CheckoutTest > describesTheTotal", "[the total of the cart]", "39.90 EUR", "41.90 EUR"],
    ["CheckoutTest > showsTheCartTotal", "39.90 EUR", "41.90 EUR"],
    ["CheckoutTest > createsTheOrder", "inventory service answered 503"],
    ["CheckoutTest > chargesVat(String, int) > [1] DE, 19", "<19>", "<18>"],
    ["CheckoutTest > chargesVat(String, int) > [2] FR, 20", "<20>", "<18>"],
    ["CheckoutTest > paysWithAnExpiredCard", "<200>", "<402>"],
    ["CheckoutTest > wrapsTheCause", "order failed", "(caused by java.lang.IllegalStateException: inventory service answered 503)"],
    ["CheckoutTest > Coupons > applies SAVE10", "<80>", "<90>"],
  ],
  "dotnet-xunit.txt": xunit,
  "dotnet-terminal.txt": xunit,
  "dotnet-nunit.txt": [
    ['ChargesVat("DE",19)', "Expected: 19", "But was: 18"],
    ["CreatesTheOrder", "inventory service answered 503"],
    ["PaysWithAnExpiredCard", "Expected: 200", "But was: 402"],
    ["ShowsTheCartTotal", "the total of the cart", "39.90 EUR", "41.90 EUR"],
    ["SumsTheInvoice", "10", "12", "sent", "draft"],
  ],
  "dotnet-mstest.txt": [
    ["CreatesTheOrder", "inventory service answered 503"],
    ["PaysWithAnExpiredCard", "<200>", "<402>"],
    ['ChargesVat ("DE",19)', "<19>", "<18>"],
    ["ShowsTheCartTotal", "the total of the cart", "39.90 EUR", "41.90 EUR"],
  ],
  "go.txt": go,
  "go-verbose.txt": go,
  "go-json.txt": go,
  // the console cuts long names
  "robot.txt": robot("A Test With A Very Long Name That Does Not Fit Into The Line Of Th..."),
  "robot-dotted.txt": robot("A Test With A Very Long Name That Does Not Fit Into The Line Of The Console Output"),
}

for (const [file, expected] of Object.entries(cases)) {
  test(file, () => {
    const failures = findFailures(fixture(file))
    assert.deepEqual(failures.map((f) => f.name), expected.map(([name]) => name))
    failures.forEach((failure, i) => {
      for (const value of expected[i].slice(1)) assert.ok(failure.text.includes(value), `${failure.name}: no ${value} in: ${failure.text}`)
      assert.ok(failure.text.length <= 400)
      assert.doesNotMatch(failure.text, /[\r\n\x1b]| {2}|(?<![A-Za-z])[A-Za-z]:[\\/]|work[\\/]shop|\.(?:ts|js|py|java|cs|go):\d/)
    })
  })
}

test("every fixture is either listed or negative", () => {
  for (const file of readdirSync(folder)) {
    if (/^(?:pass|neg)-/.test(file)) assert.deepEqual(findFailures(fixture(file)), [], file)
    else assert.ok(file in cases, file)
  }
})

test("Windows line endings", () => {
  for (const [file, expected] of Object.entries(cases)) {
    const failures = findFailures(fixture(file).replace(/\r?\n/g, "\r\n"))
    assert.equal(failures.length, expected.length, file)
  }
})

test("[qa-result] lines", () => {
  const output = [
    '[qa-result] {"check":"cart total","status":"FAIL","observed":"got 41.90,\\n  want 39.90"}',
    '12:00:01 app | [qa-result] {"check":"vat","status":"failed","observed":"18"}',
    '[qa-result] {"check":"address","status":"PASS","observed":"ok"}',
    '[qa-result] {"check":"broken","status":"FAIL",',
    "console.log(`[qa-result] ${JSON.stringify(result)}`)",
    '[qa-result] {"check":"cart total","status":"FAIL","observed":"again"}',
  ].join("\n")
  assert.deepEqual(findFailures(output), [
    { name: "cart total", text: "got 41.90, want 39.90" },
    { name: "vat", text: "18" },
  ])
})

test("user patterns", () => {
  const output = "CHECK refund: broken (got 3)\nCHECK stock: ok\nCHECK mail: broken"
  assert.deepEqual(findFailures(output, [/^check (?<name>\w+): broken(?: \((?<text>.*)\))?$/im]), [
    { name: "refund", text: "got 3" },
    { name: "mail", text: "" },
  ])
})

test("file paths do not leave the PC", () => {
  const paths = "C:\\Users\\Jane Doe\\shop\\cart.json nor /home/jane/shop/cart.py:3 (./src/pay.ts:4:1)"
  const observed = `cannot open ${paths}, see http://shop.test/api/a.json`
  const [{ text }] = findFailures(`[qa-result] ${JSON.stringify({ check: "c", status: "FAIL", observed })}`)
  assert.doesNotMatch(text, /Jane|jane|cart\.|pay\.ts/)
  assert.match(text, /http:\/\/shop\.test\/api\/a\.json/)
})

test("only the last 2 MB are read", () => {
  const early = '[qa-result] {"check":"early","status":"FAIL","observed":"x"}\n'
  const late = '[qa-result] {"check":"late","status":"FAIL","observed":"y"}\n'
  assert.deepEqual(findFailures(early + "ok\n".repeat(1_000_000) + late).map((f) => f.name), ["late"])
})

test("5 MB in under a second", () => {
  const everything = Object.keys(cases).map(fixture).join("\n")
  const hostile = [
    " ".repeat(100_000) + "x | FAIL |",
    "  1) " + "a.".repeat(50_000),
    "C:\\" + "a ".repeat(50_000),
    "/home/" + "a/".repeat(50_000),
    "[qa-result] " + "{".repeat(100_000),
    "\x1b]".repeat(50_000),
    "a" + " ".repeat(100_000) + "Time elapsed: 1 s <<< FAILURE!",
    "___ a" + "_".repeat(100_000) + "x",
    " FAIL a".repeat(10_000),
    "  1 failing",
    "  1) title\n".repeat(5_000),
    " FAIL  a.test.ts > same header\n".repeat(5_000),
    "--- FAIL: " + "a/".repeat(2_000) + " (0.00s)",
  ].join("\n")
  const spaces = "Tests: 1\n  ● a\n\n    Expected\n" + " ".repeat(4_000) + "x\n"
  for (const unit of [everything, hostile, spaces, "a" + " ".repeat(3_900) + "b!\n", "a".repeat(5_000) + "\n", "=".repeat(80) + "\n"]) {
    const output = unit.repeat(Math.ceil((5 * 1024 * 1024) / unit.length))
    const start = performance.now()
    findFailures(output)
    const took = performance.now() - start
    assert.ok(took < 1000, `${Math.round(took)} ms for ${unit.slice(0, 40)}`)
  }
})

test("the class of an exception alone does not make two failures one problem", () => {
  const failures = findFailures(fixture("gradle.txt"))
  assert.deepEqual(groupFailures(failures, 20), failures)
})

test("groups failures with the same cause", () => {
  const down = (i: number) => ({
    name: `order ${i}`,
    text: `503 for order ${1000 + i} id 3f2a9c1e-1b2c-4d5e-8f90-12345678abc${i} at 2026-12-22T10:00:0${i}Z, user "cus_9fKs${i}"`,
  })
  const grouped = groupFailures([down(1), { name: "cart", text: "expected a to be b" }, down(2), down(3)])
  assert.deepEqual(grouped, [
    { name: "order 1 and 2 more", text: `${down(1).text} (the same in 3 tests)` },
    { name: "cart", text: "expected a to be b" },
  ])
})

test("keeps the first groups and counts the rest", () => {
  const failures = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "eta"].map((word, i) => ({ name: `t${i}`, text: word }))
  const grouped = groupFailures(failures)
  assert.deepEqual(grouped.map((f) => f.name), ["t0", "t1", "t2", "t3", "t4"])
  assert.equal(grouped[4].text, "epsilon (3 other failures not listed)")
  assert.equal(groupFailures(failures, 1)[0].text, "alpha (7 other failures not listed)")
  assert.deepEqual(groupFailures([]), [])
})
