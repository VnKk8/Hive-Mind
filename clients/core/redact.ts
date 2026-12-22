import shared from "../../shared/redact.json" with { type: "json" }

const rules = shared.rules.map((r) => ({ pattern: new RegExp(r.pattern, `g${r.flags}`), replace: r.replace }))
const cards = new RegExp(shared.cards.pattern, "g")

function luhn(number: string) {
  const digits = number.replace(/\D/g, "").split("").reverse().map(Number)
  return digits.reduce((sum, d, i) => sum + (i % 2 === 0 ? d : d > 4 ? d * 2 - 9 : d * 2), 0) % 10 === 0
}

/** Takes out passwords, keys, tokens, card numbers and email addresses before anything leaves this PC. The server does it again. */
export function redact(text: string): string {
  for (const { pattern, replace } of rules) text = text.replace(pattern, replace)
  return text.replace(cards, (number) => (luhn(number) ? shared.cards.replace : number))
}

/** The same for everything inside a tool call. */
export function redactAll(value: unknown): unknown {
  if (typeof value === "string") return redact(value)
  if (Array.isArray(value)) return value.map(redactAll)
  if (value && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, redactAll(v)]))
  return value
}
