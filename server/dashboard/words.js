// How the words of agents are shown: what they write as a list becomes a list, and long texts get paragraphs.
// This only finds the form. dashboard.js puts it on the page as text, never as HTML.

const ITEM = /^(?:[-*•]|(\d{1,2})[.)])\s+(?=\S)/
const LONG = 220, PART = 100
/** A dot after these ends no sentence. */
const SHORT = /(?:^|[\s(])(?:e\.g|i\.e|etc|vs|no|nr|approx|incl|resp|[a-z])\.$/i

/** The parts of a text: { is: "p" | "code", text } or { is: "ul" | "ol", items }. */
function blocks(text) {
  const out = []
  let code = null
  for (const line of text.split("\n")) {
    if (line.trim().startsWith("```")) {
      if (code) code = null
      else out.push((code = { is: "code", text: "" }))
      continue
    }
    if (code) { code.text += (code.text && "\n") + line; continue }
    const all = numbers(line), item = !all && line.match(ITEM), last = out.at(-1)
    if (all) {
      const items = all.map((m, i) => line.slice(m.index + m[0].length, all[i + 1]?.index).trim().replace(/[,;]$/, ""))
      out.push(...(all[0].index ? sentences(line.slice(0, all[0].index).trim()) : []), { is: "ol", items })
    } else if (item) {
      const is = item[1] ? "ol" : "ul", words = line.slice(item[0].length)
      last?.is === is ? last.items.push(words) : out.push({ is, items: [words] })
    } else if (/^#{1,6}\s+\S/.test(line)) out.push({ is: "p", text: `**${line.replace(/^#+\s+|\*\*/g, "").trim()}**` })
    else if (line.trim()) out.push(...sentences(line.trim()))
  }
  return out.filter((b) => b.items || b.text)
}

/** Many agents write a list in one line, like "Known limits: (1) this, (2) that." */
function numbers(line) {
  const all = [...line.matchAll(/(?:^|\s)\(?(\d{1,2})\)\s+(?=\S)/g)]
  return all.length > 1 && all.every((m, i) => Number(m[1]) === i + 1) ? all : null
}

/** Paragraphs of a few sentences each. */
function sentences(text) {
  const out = []
  let from = 0, seen = 0, inCode = false
  if (text.length > LONG)
    for (const m of text.matchAll(/[.!?]["')`]?\s+(?=[A-Z"'`(])/g)) {
      const end = m.index + m[0].trimEnd().length
      for (; seen < end; seen++) if (text[seen] === "`") inCode = !inCode
      if (inCode || end - from < PART || text.length - end < PART / 2 || SHORT.test(text.slice(Math.max(0, m.index - 8), m.index + 1))) continue
      out.push(text.slice(from, end))
      from = m.index + m[0].length
    }
  return [...out, text.slice(from)].map((text) => ({ is: "p", text }))
}

/** What stands out in a line: `code`, **strong** words, and values like held=true or guest_places. A web address stays whole. */
function pieces(text) {
  const out = [], add = (is, text) => text && (is === "text" && out.at(-1)?.is === is ? (out.at(-1).text += text) : out.push({ is, text }))
  let from = 0
  for (const m of text.matchAll(/https?:\/\/\S+|`([^`]+)`|\*\*(?=\S)([^*]+)\*\*|\b[\w.-]{1,60}=[\w+-]+(?:[.:][\w+-]+)*|\b[A-Za-z0-9]+(?:_[A-Za-z0-9]+)+\b/g)) {
    add("text", text.slice(from, m.index))
    if (m[2]) add("strong", m[2].replaceAll("`", ""))
    else add(m[0].startsWith("http") ? "text" : "code", m[1] ?? m[0])
    from = m.index + m[0].length
  }
  add("text", text.slice(from))
  return out
}

/** An answer that Hive wrote into the knowledge base, in its parts. null: somebody else wrote this text. */
function settled(text) {
  const m = text.match(/^(?:Failed check|Question) in [^:]{1,200}: ([\s\S]+?) Settled: ([\s\S]+?)(?: Colleagues said: ([\s\S]+))?$/)
  return m && { about: m[1], answer: m[2], said: m[3] ? m[3].split(" / ") : [] }
}

/** One page of a long list: its entries are `from` up to `to`, and `near` are the pages to choose from. null stands for those left out. */
function leafOf(count, per, wanted = 1) {
  const last = Math.max(1, Math.ceil(count / per)), at = Math.min(wanted, last), near = []
  for (let n = 1; n <= last; n++) {
    // The first, the last and those next to it. One alone is shown too, because dots would take the same room.
    if (n === 1 || n === last || Math.abs(n - at) < 2 || (n === 2 && at === 4) || (n === last - 1 && at === last - 3)) near.push(n)
    else if (near.at(-1) !== null) near.push(null)
  }
  return { at, last, from: (at - 1) * per, to: at * per, near }
}
