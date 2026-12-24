// The dashboard. Words of agents appear only under "My agents" and "Answers", everywhere else there are just numbers and teams.
const page = document.querySelector("#page"), bar = document.querySelector("header")
let me = null, timer = 0

// The theme follows the computer until somebody chooses the other one here.
const night = matchMedia("(prefers-color-scheme: dark)")
let theme = null
try { theme = localStorage.getItem("theme") } catch {}
function paint() {
  const root = document.documentElement, dark = theme ? theme === "dark" : night.matches, button = document.querySelector("#theme")
  theme ? (root.dataset.theme = theme) : delete root.dataset.theme
  button.title = dark ? "Light theme" : "Dark theme"
  button.setAttribute("aria-label", button.title)
  button.querySelector("path").setAttribute("d", dark ? "M12 7.500a4.500 4.500 0 1 0 0 9 4.500 4.500 0 0 0 0-9ZM12 1.500v2M12 20.500v2M1.500 12h2M20.500 12h2M4.600 4.600 6 6M18 18l1.400 1.400M19.400 4.600 18 6M6 18l-1.400 1.400" : "M20 14.500A8.500 8.500 0 0 1 9.500 4a8.500 8.500 0 1 0 10.500 10.500Z")
}
document.querySelector("#theme").addEventListener("click", () => {
  const other = (theme ? theme === "dark" : night.matches) ? "light" : "dark"
  theme = other === (night.matches ? "dark" : "light") ? null : other
  try { theme ? localStorage.setItem("theme", theme) : localStorage.removeItem("theme") } catch {}
  paint()
})
night.addEventListener("change", paint)
paint()

/** el("p", {class: "soft"}, "text", child). Text is always text, never HTML. */
function el(tag, attributes = {}, ...children) {
  const svg = ["svg", "g", "path", "circle", "ellipse", "text", "line", "rect", "title", "mask"].includes(tag)
  const node = svg ? document.createElementNS("http://www.w3.org/2000/svg", tag) : document.createElement(tag)
  for (const [k, v] of Object.entries(attributes)) {
    if (k.startsWith("on")) node.addEventListener(k.slice(2), v)
    else if (typeof v === "boolean") node.toggleAttribute(k, v)
    else if (v != null) node.setAttribute(k, v)
  }
  node.append(...shown(children))
  return node
}
const shown = (children) => children.flat(Infinity).filter((c) => c != null && c !== false)
const show = (...children) => page.replaceChildren(...shown(children))

// ---- the brush: every stroke is made of single bristles that run dry, always the same for the same name

const seedOf = (text) => [...text].reduce((h, c) => Math.imul(h ^ c.codePointAt(0), 16777619), 2166136261)
const dice = (s) => () => { s = (s + 0x6d2b79f5) | 0; let t = Math.imul(s ^ (s >>> 15), 1 | s); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296 }
const wave = (roll) => { const v = Array.from({ length: 64 }, roll); return (x) => { const i = Math.floor(x), f = x - i, e = f * f * (3 - 2 * f); return v[i & 63] * (1 - e) + v[(i + 1) & 63] * e } }
const ease = (x, a, b) => { const t = Math.min(1, Math.max(0, (x - a) / (b - a))); return t * t * (3 - 2 * t) }
const line = (points, close) => points.map(([x, y], i) => `${i ? "L" : "M"}${x.toFixed(1)} ${y.toFixed(1)}`).join("") + (close ? "Z" : "")
/** One stroke along these points, `wide` across. `dry` says how early the bristles lose their colour, from 0 to 1. */
function stroke(points, wide, color, seed, dry = .6) {
  const at = [points[0]], step = 4
  let rest = 0
  for (let i = 1; i < points.length; i++) {
    const [ax, ay] = points[i - 1], [bx, by] = points[i], d = Math.hypot(bx - ax, by - ay)
    let k = step - rest
    for (; k <= d; k += step) at.push([ax + (bx - ax) * k / d, ay + (by - ay) * k / d])
    rest = d - k + step
  }
  const roll = dice(seed), last = Math.max(1, at.length - 1), hairs = Math.max(5, Math.round(wide * 1.3)), tones = [.38, .55, .72, .9], drawn = tones.map(() => "")
  const across = at.map((_, i) => { const a = at[Math.max(0, i - 2)], b = at[Math.min(last, i + 2)], d = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1; return [(a[1] - b[1]) / d, (b[0] - a[0]) / d] })
  for (let h = 0; h < hairs; h++) {
    const u = (h + .5) / hairs * 2 - 1, rough = wave(roll), from = roll() * .03, to = 1 - roll() * roll() * .16 * (.3 + dry), tone = Math.floor(roll() * tones.length)
    let run = []
    const lift = () => { if (run.length > 1) drawn[tone] += line(run); run = [] }
    at.forEach(([x, y], i) => {
      const t = i / last, press = (.62 + .38 * ease(t, 0, .09)) * (1 - .34 * ease(t, .8, 1)), o = u * wide / 2 * press + (rough(i / 26 + 30) - .5) * wide * .07
      if (t < from || t > to || rough(i / 11) < dry * (.08 + .7 * ease(t, .3, 1)) + .16 * dry * u ** 4) lift()
      else run.push([x + across[i][0] * o, y + across[i][1] * o])
    })
    lift()
  }
  return tones.map((tone, i) => drawn[i] && el("path", { class: "hair", d: drawn[i], stroke: color, opacity: tone, "stroke-width": (wide / hairs * (1.25 + i * .22)).toFixed(2) }))
}
/** The brush pressed down once: full in the middle, uneven at the rim. */
function dab(x, y, size, color, seed, layers = 3) {
  const roll = dice(seed), ring = (k) => { const v = wave(roll); return line(Array.from({ length: 30 }, (_, i) => { const a = i / 30 * 2 * Math.PI, e = size * k * (.93 + .16 * (i < 24 ? v(i / 3) : v(8) + (v(0) - v(8)) * (i - 24) / 6)); return [x + Math.cos(a) * e, y + Math.sin(a) * e] }), true) }
  return Array.from({ length: layers }, (_, i) => el("path", { d: ring(i ? 1.02 + i * .05 : .97), fill: color, opacity: i ? .34 : 1 }))
}
/** A cell of the comb, painted in one go: it starts at a corner and stops just short of closing. */
function comb(x, y, size, turn = 0, span = 5.86) {
  const corner = (i) => { const a = (i + turn + .5) / 6 * 2 * Math.PI; return [x + Math.cos(a) * size, y + Math.sin(a) * size] }, mix = (a, b, t) => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], all = []
  for (let k = 0; k < 7; k++) {
    const [a, b, c] = [corner(k), corner(k + 1), corner(k + 2)], p = mix(a, b, .78), q = mix(b, c, .22)
    for (let i = 0; i <= 10; i++) all.push([k + i * .056, mix(a, b, .22 + i * .056)])
    for (let i = 1; i < 10; i++) all.push([k + .56 + i * .044, mix(mix(p, b, i / 10), mix(b, q, i / 10), i / 10)])
  }
  return all.filter(([t]) => t <= span).map(([, point]) => point)
}
/** A straight stroke as long as the share it stands for. */
const swatch = (color) => el("svg", { class: "swatch", viewBox: "0 0 30 18", "aria-hidden": "true" }, stroke([[3, 9], [27, 9]], 12, color, 3, .2))
const swipe = (share, color, seed) => el("svg", { class: "swipe", viewBox: "0 0 320 18", "aria-hidden": "true" }, share > 0 && stroke([[2, 9], [Math.max(9, 318 * share), 9]], 13, color, seed, .3))

const brush = () => el("svg", { class: "brush", viewBox: "0 0 220 14", "aria-hidden": "true" }, el("path", { d: "M2 9C30 3 66 2 104 3.500 146 5 178 3 214 6l3 1.500-9 .500c-40 2-70 .500-106 1.500C70 10.500 40 12.500 8 12.500Z" }))
/** A small painted sign in front of what is no ordinary message: a stack of pages, a cell of the comb, a tick. */
const SIGNS = { base: ["var(--blue)", [[8, 20], [94, 17]], [[8, 50], [94, 50]], [[8, 82], [94, 79]]], memory: ["var(--honey)", [[42, 12], [50, 8], [87, 29], [87, 71], [50, 92], [13, 71], [13, 29], [36, 16]]], answer: ["var(--mint)", [[10, 52], [38, 82], [92, 14]]] }
const sign = (kind) => { const [color, ...strokes] = SIGNS[kind]; return el("svg", { class: "sign", viewBox: "0 0 100 100", "aria-hidden": "true" }, strokes.map((s, i) => stroke(s, 18, color, 11 + i, .1))) }
const title = (text, more) => [el("h1", {}, text), brush(), more && el("p", { class: "soft" }, more)]

async function api(path, method = "GET", body) {
  const r = await fetch(path, { method, headers: { "x-hive": "dashboard", ...(body === undefined ? {} : { "content-type": "application/json" }) }, body: body === undefined ? undefined : JSON.stringify(body) })
    .catch(() => { throw Object.assign(new Error("The Hive server cannot be reached."), { lost: true }) })
  const answer = r.status === 204 ? {} : await r.json().catch(() => ({}))
  if (r.status === 401 && path !== "/v1/login") { const before = me; me = null; if (before) { bar.hidden = true; door("You have been signed out. Please sign in again.") } }
  if (!r.ok) throw new Error(answer.error ?? `The server answered with ${r.status}.`)
  return answer
}
const say = (text, good) => el("p", { class: `say ${good ? "good" : "bad"}`, role: "status" }, text)

let quiet = 0
/** A short word at the edge of the page about what just happened. */
function toast(text, bad) {
  const box = document.querySelector("#toast")
  box.textContent = text
  box.className = bad ? "bad" : "shown"
  clearTimeout(quiet)
  quiet = setTimeout(() => { box.className = "" }, 4000)
}
/** Does something and says how it went. */
const doing = async (what, ok) => { try { await what(); toast(ok) } catch (x) { toast(x.message, true) } }

/** Text to copy with a button next to it. */
function code(text) {
  const box = el("pre", { tabindex: 0 }, text)
  return el("div", { class: "code" }, box, el("button", { class: "quiet", type: "button", onclick: () => copy(text, box) }, "Copy"))
}
async function copy(text, box) {
  try { await navigator.clipboard.writeText(text); toast("Copied") } catch {
    getSelection().selectAllChildren(box)
    toast("Marked. Press Ctrl+C to copy it")
  }
}

/** What was already on the page keeps its state, whatever is new comes as it wants. */
function keepOpen(draw) {
  const before = new Map([...page.querySelectorAll("details")].map((d) => [d.dataset.key, d.open]))
  draw()
  for (const d of page.querySelectorAll("details")) if (before.has(d.dataset.key)) d.open = before.get(d.dataset.key)
}

function confirmed(question, action) {
  return new Promise((done) => {
    const box = el("dialog", { onclose: () => { box.remove(); done(box.returnValue === "yes") } }, el("form", { method: "dialog" }, el("p", {}, question), el("menu", {}, el("button", { class: "quiet", value: "no" }, "Cancel"), el("button", { value: "yes" }, action))))
    document.body.append(box); box.showModal()
  })
}

function door(problem) {
  const token = el("input", { type: "password", autocomplete: "current-password", required: true, id: "token" })
  show(el("div", { class: "door" }, title("Sign in to Hive", "Use the personal token you got from your admin."), el("form", { class: "tall", onsubmit: async (e) => {
    e.preventDefault()
    try { await api("/v1/login", "POST", { token: token.value }); me = await api("/v1/me"); route() } catch (x) { door(x.message) }
  } }, el("label", {}, "Your token", token), problem && say(problem), el("div", {}, el("button", {}, "Sign in")))))
  token.focus()
}

// ---- live

const words = { joined: "started working", "check failed": "has a failed check", question: "asked everybody a question", hint: "got a possible link", "room opened": "met in a room", "room grew": "are in a room that grew", message: "said something", solved: "settled a problem", "room closed": "left their room" }
const clock = (s) => new Date(s * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })
const long = (s) => s < 60 ? "less than a minute" : s < 5400 ? `${Math.round(s / 60)} min` : `${Math.round(s / 3600)} h`
const openFor = (s) => s < 60 ? "just opened" : `open for ${long(s)}`
/** The time, and the day if it was not today. */
const when = (s) => { const d = new Date(s * 1000); return d.toDateString() === new Date().toDateString() ? clock(s) : `${d.toLocaleDateString([], { day: "numeric", month: "short" })}, ${clock(s)}` }
const since = (unix) => Date.now() / 1000 - unix
const many = (n, one, more = one + "s") => `${n.toLocaleString()} ${n === 1 ? one : more}`
const list = (names) => names.length < 2 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`
const crowd = (teams) => list(Object.entries(teams).map(([t, n]) => n > 1 ? `${t} (${n})` : t))
/** Where a room stands. When all of them have finished, some may still answer for a few minutes. */
const stands = (r) => r.helps ? `Finished, still helping for ${many(r.helps, "minute")}` : ROOM[r.state]
const ROOM = { waiting: "Nobody has spoken yet", talking: "They are talking", quiet: "All of them have finished for now", settled: "Settled", closed: "Closed" }
const ALONE = { searching: "Hive is looking for somebody", maybe: "Hive found a possible link, the agent can ask", nobody: "Nobody online knows about it yet", open: "Not looked at yet" }

/** Long lists start short, until somebody wants to see everything. */
let whole = false
const FEW = 6

/** What was clicked: a room or a team. Everything else on the page steps back. */
let picked = null
const isPicked = (kind, name) => picked?.kind === kind && picked.name === name
const pick = (kind, name) => { picked = !kind || isPicked(kind, name) ? null : { kind, name }; seen = ""; live() }
const only = () => (picked.kind === "team" ? picked.name : "one room")
const roomFits = (r) => !picked || (picked.kind === "room" ? r.id === picked.name : picked.name in r.teams)
const button = (key, action, attributes) => ({ ...attributes, "data-key": key, role: "button", tabindex: 0, onclick: action, onkeydown: (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); action() } } })

/** What is on the map since when. New things paint themselves, everything else stays as it is. */
const born = new Map()
const phone = matchMedia("(max-width: 40rem)")
phone.addEventListener("change", () => { seen = "" })
const still = matchMedia("(prefers-reduced-motion: reduce)")
/** Lets a stroke grow along its own way, `wait` ms after it came up. */
function grow(key, way, wide, [W, H], wait, ...strokes) {
  if (!born.has(key)) born.set(key, Date.now() + wait)
  const age = Date.now() - born.get(key)
  if (still.matches || age > 1100) return strokes
  const id = `grow-${seedOf(key) >>> 0}`, path = el("path", { d: line(way), pathLength: 1, "stroke-width": wide * 1.7 })
  path.style.animationDelay = `${-age}ms`
  return [el("mask", { id, class: "grow", maskUnits: "userSpaceOnUse", x: 0, y: 0, width: W, height: H }, path), el("g", { mask: `url(#${id})` }, strokes)]
}

const count = (t) => [t.working && `${t.working} working`, t.helping && `${t.helping} still helping`, t.sessions > t.working + t.helping && `${t.sessions - t.working - t.helping} idle`].filter(Boolean).join(", ")
const MOST = 12, weight = (r) => (roomFits(r) ? 4 : 0) + (r.mine ? 2 : 0) + (r.state === "talking" ? 1 : 0)
/** Teams as cells of a comb on a ring, with their agents inside, and the open rooms between them. */
function map(data, open) {
  const n = data.teams.length, rooms = [...open].sort((a, b) => weight(b) - weight(a)).slice(0, MOST), slim = phone.matches, size = n > 12 ? 30 : n > 8 ? 42 : n > 5 || slim ? 54 : n > 2 ? 66 : 84, W = slim ? 620 : 900, H = n === 1 ? 440 : (n > 12 ? 860 : n > 8 ? 720 : 600) + (slim ? 160 : 0), box = [W, H]
  const svg = el("svg", { class: "map", viewBox: `0 0 ${W} ${H}`, role: "group", "aria-label": `${many(n, "team")} online, ${many(open.length, "open room")}` })
  const place = {}
  data.teams.forEach((t, i) => { const a = i / n * 2 * Math.PI - (n === 2 ? Math.PI : Math.PI / 2); place[t.name] = n === 1 ? [W / 2, H * .46] : [W / 2 + (slim ? 212 : 335) * Math.cos(a), H / 2 + (H / 2 - size - 64) * Math.sin(a)] })
  // The names stand on the outer side, so nothing crosses them on its way to a room.
  const side = (y) => (y < H / 2 ? -1 : 1)
  // Every room starts between its teams. Then they push each other apart until none covers another.
  const spots = rooms.map((r, i) => {
    const seats = Object.keys(r.teams).map((t) => place[t]).filter(Boolean), mean = (k) => seats.reduce((a, p) => a + p[k], 0) / (seats.length || 1), people = Object.values(r.teams).reduce((a, b) => a + b, 0)
    return { r, seats, people, size: Math.min(34, 19 + people * 2), x: mean(0) * .5 + W / 4 + Math.cos(i * 2.4), y: mean(1) * .5 + H / 4 + Math.sin(i * 2.4) }
  }).filter((s) => s.seats.length)
  const gap = spots.length > 8 ? 74 : 120
  for (let step = 0; step < 120; step++) for (const a of spots) for (const b of spots) {
    const dx = b.x - a.x, dy = b.y - a.y, d = Math.hypot(dx, dy) || 1
    if (a !== b && d < gap) { const f = (gap - d) / d / 4; a.x -= dx * f; a.y -= dy * f; b.x += dx * f; b.y += dy * f }
    // A team keeps free space around its cell and its two lines of text.
    if (a === b) for (const [x, y] of Object.values(place)) {
      const u = (a.x - x) / 126, v = (a.y - y - side(y) * 20) / (size + 62), e = Math.hypot(u, v) || .01
      if (e < 1) { a.x += u / e * (1 - e) * 60; a.y += v / e * (1 - e) * 50 }
    }
  }
  const HONEY = "var(--honey)", INK = "var(--ink)", look = (r) => `${r.state} ${roomFits(r) ? "" : "away"}`
  spots.forEach(({ r, seats, size: own, x, y }, i) => svg.append(el("g", { class: `link ${look(r)}` }, seats.map(([a, b], k) => {
    const cx = (x + a) / 2 + (b - y) * .14, cy = (y + b) / 2 - (a - x) * .14, all = Array.from({ length: 41 }, (_, i) => { const t = i / 40, q = 1 - t; return [q * q * a + 2 * q * t * cx + t * t * x, q * q * b + 2 * q * t * cy + t * t * y] })
    const way = all.filter(([px, py]) => Math.hypot(px - a, py - b) > size + 9 && Math.hypot(px - x, py - y) > own - 4)
    return way.length > 1 && grow(`link-${r.id}-${k}`, way, 9, box, 500 + i * 60, stroke(way, r.state === "waiting" ? 4 : 8, HONEY, seedOf(r.id + k), .75))
  }))))
  data.teams.forEach((t, i) => {
    const [x, y] = place[t.name], seed = seedOf(t.name), mine = t.name === me.team, way = comb(x, y, size, (seed >>> 0) % 6), wide = size * .24, up = side(y) < 0, head = up ? y - size - (mine ? 48 : 40) : y + size + 28, under = head + 10
    const near = !picked || isPicked("team", t.name) || open.some((r) => roomFits(r) && t.name in r.teams)
    // One dot for each agent, from the middle outwards. The full ones are working, and those with honey have finished and still help.
    const dots = Array.from({ length: Math.min(19, t.sessions) }, (_, k) => k < (t.sessions === 1 ? 1 : t.sessions < 6 ? 0 : 1) ? [0, 0] : null), tight = t.sessions > 7
    const first = dots.filter(Boolean).length, inner = Math.min(6, t.sessions - first), dot = size * (tight ? .115 : .15)
    for (let k = first; k < dots.length; k++) { const o = k - first, outer = o >= inner, count = outer ? dots.length - first - inner : inner, a = ((outer ? o - inner : o) / count + (outer ? .04 : 0)) * 2 * Math.PI - Math.PI / 2, e = size * (outer ? .6 : tight ? .32 : t.sessions === 2 ? .24 : .4); dots[k] = [Math.cos(a) * e, Math.sin(a) * e] }
    svg.append(el("g", button(`team-${t.name}`, () => pick("team", t.name), { class: `pick ${near ? "" : "away"}`, "aria-label": `${t.name}${mine ? ", your team" : ""}, ${count(t)}${t.open ? `, ${many(t.open, "open problem")}` : ""}`, "aria-pressed": String(isPicked("team", t.name)) }),
      el("path", { class: "ground", d: line(comb(x, y, size, 0, 6), true) }), grow(`team-${t.name}`, way, wide, box, i * 70, stroke(way, wide, INK, seed, t.working ? .5 : .95)),
      dots.map(([dx, dy], k) => k < t.working ? dab(x + dx, y + dy, dot, INK, seed + k, 2) : k < t.working + t.helping ? [el("path", { class: "idle helps", d: line(comb(x + dx, y + dy, dot * 1.15, 0, 6), true) }), dab(x + dx, y + dy, dot * .62, HONEY, seed + k, 2)] : el("path", { class: "idle", d: line(comb(x + dx, y + dy, dot, 0, 6), true) })),
      el("text", { x, y: head }, t.name.length > 16 ? t.name.slice(0, 15) + "…" : t.name),
      mine && grow("home", [[x - 44, under], [x + 46, under - 2]], 7, box, 700, stroke([[x - 44, under], [x + 46, under - 2]], 6, HONEY, seed, .5)),
      el("text", { x, y: head + (mine ? 34 : 26), class: "small" }, `${count(t)}${t.open ? `, ${t.open} open` : ""}`)))
  })
  spots.forEach(({ r, people, size: own, x, y }, i) => {
    const key = `room-${r.id}`, waits = r.state === "waiting", ring = Array.from({ length: 50 }, (_, k) => { const a = (k / 52 + (seedOf(r.id) >>> 0) % 7 / 7) * 2 * Math.PI; return [x + Math.cos(a) * own, y + Math.sin(a) * own] })
    if (!born.has(key)) born.set(key, Date.now() + 900 + i * 60)
    const fresh = !still.matches && Date.now() - born.get(key) < 700, g = el("g", button(`map-${r.id}`, () => pick("room", r.id), { class: `pick room ${look(r)} ${fresh ? "new" : ""}`, "aria-label": `Room of ${crowd(r.teams)}. ${stands(r)}`, "aria-pressed": String(isPicked("room", r.id)) }),
      el("circle", { class: "ground", cx: x, cy: y, r: own }), waits ? stroke(ring, 7, HONEY, seedOf(r.id), .45) : dab(x, y, own, HONEY, seedOf(r.id)), el("text", { x, y: y + 8 }, String(people)))
    if (fresh) g.style.animationDelay = `${born.get(key) - Date.now()}ms`
    svg.append(g)
  })
  const here = new Set([...data.teams.map((t) => `team-${t.name}`), ...open.flatMap((r) => [`room-${r.id}`, ...Object.keys(r.teams).map((_, k) => `link-${r.id}-${k}`)]), "home"])
  for (const key of born.keys()) if (!here.has(key)) born.delete(key)
  return svg
}

/** How many problems there were each hour, and for how many of them somebody was found. */
function hours(all) {
  const W = 480, H = 120, top = Math.max(4, ...all.map((h) => h.problems)), step = W / all.length, tall = (n) => n / top * (H - 26)
  return el("svg", { class: "hours", viewBox: `0 0 ${W} ${H}`, role: "img", "aria-label": `Problems per hour, at most ${top}` }, all.map((h, i) => el("g", {}, el("title", {}, `${clock(h.at)}: ${many(h.problems, "problem")}, somebody found for ${h.found}`),
    el("rect", { x: i * step, y: 0, width: step, height: H, fill: "transparent" }), [[h.problems, "var(--bar)", 5], [h.found, "var(--honey)", 9]].map(([n, color, seed]) => n > 0 && stroke([[(i + .5) * step, H - 22], [(i + .5) * step, H - 22 - Math.max(5, tall(n))]], step - 5, color, seed + i, .15)),
    i % 6 === 2 && el("text", { x: i * step + step / 2, y: H - 4 }, clock(h.at)))), el("line", { x1: 0, x2: W, y1: H - 21, y2: H - 21 }))
}

function results(r) {
  if (!r.problems) return [el("h2", {}, "The last 24 hours"), el("p", { class: "soft" }, "No agent has reported a problem yet. When a check fails, you will see here whether Hive could help and how fast.")]
  const row = (name, n, color) => el("li", {}, el("span", {}, name), el("b", {}, n.toLocaleString()), swipe(n / r.problems, color, seedOf(name)))
  return [el("h2", {}, "The last 24 hours"),
    el("p", { class: "lead" }, r.found ? `Hive found somebody for ${r.found} of ${many(r.problems, "problem")}, usually ${r.usual_seconds < 60 ? `within ${many(Math.max(1, r.usual_seconds), "second")}` : `after ${long(r.usual_seconds)}`}.` : `${many(r.problems, "problem")}, and nobody online knew about ${r.problems === 1 ? "it" : "them"}.`),
    el("div", { class: "results" },
      el("ul", { class: "steps" }, row("Failed checks and questions", r.problems, "var(--bar)"), row("Somebody was found", r.found, "var(--honey)"), row("Hive already had the answer", r.kept, "var(--blue)"), row("Settled", r.settled, "var(--mint)")),
      el("div", {}, hours(r.hours), el("p", { class: "soft key" }, el("span", {}, swatch("var(--bar)"), "Problems per hour"), el("span", {}, swatch("var(--honey)"), "Somebody was found"))),
      r.helped.length > 0 && el("div", {}, el("h3", {}, "Who helped whom"), el("ul", { class: "facts" }, r.helped.map((h) => el("li", {}, h.from === h.to ? `${h.from} helped each other` : `${h.from} helped ${h.to}`, el("b", {}, h.times === 1 ? "once" : `${h.times} times`))))))]
}

/** The same thing several times in a row is one line. */
function log(events, most = 12) {
  const lines = []
  for (const e of events) {
    const text = `${list(e.teams)} ${words[e.what] ?? e.what}`
    if (lines.at(-1)?.text === text) lines.at(-1).n++; else lines.push({ text, at: e.at, n: 1 })
  }
  return el("ul", { class: "log" }, lines.slice(0, most).map((l) => el("li", {}, el("time", {}, clock(l.at)), l.n > 1 ? `${l.text} (${l.n} times)` : l.text)))
}

let seen = ""
/** The room to open on the page "My agents". */
let goal = null
/** Draws again only if something has changed, and keeps the focus where it was. */
function redraw(data, draw) {
  const now = JSON.stringify(data, (k, v) => (/seconds$/.test(k) && k !== "usual_seconds" ? Math.floor(v / 60) : k === "ms" ? undefined : v))
  if (now === seen) return
  seen = now
  const key = document.activeElement?.dataset?.key
  keepOpen(draw)
  if (key) page.querySelector(`[data-key="${CSS.escape(key)}"]`)?.focus()
}

async function live() {
  const data = await api("/v1/overview")
  if (location.hash && location.hash !== "#live") return
  const unsolved = data.problems.filter((p) => p.state !== "room").length
  document.title = `${unsolved ? `(${unsolved}) ` : ""}Live, Hive`
  const s = data.search, k = data.knowledge, open = data.rooms.filter((r) => r.open), working = data.teams.reduce((a, t) => a + t.working, 0), online = data.teams.reduce((a, t) => a + t.sessions, 0)
  if (picked && !(picked.kind === "room" ? open.some((r) => r.id === picked.name) : data.teams.some((t) => t.name === picked.name))) picked = null
  const free = data.problems.filter((p) => p.state !== "room"), talked = data.problems.length - free.length
  const alone = free.filter((p) => !picked || (picked.kind === "team" && picked.name === p.team)).sort((a, b) => (b.state === "nobody") - (a.state === "nobody") || b.seconds - a.seconds)
  const rooms = open.filter(roomFits).sort((a, b) => b.mine - a.mine), some = (all) => whole || picked ? all : all.slice(0, FEW)
  const events = data.events.filter((e) => !picked || (picked.kind === "room" ? e.room === picked.name : e.teams.includes(picked.name)))
  const room = (r) => el("li", {}, el("button", { class: `card ${r.state}`, "data-key": `room-${r.id}`, "aria-pressed": String(isPicked("room", r.id)), onclick: () => pick("room", r.id) }, el("span", {}, crowd(r.teams), r.mine && el("em", {}, "your agent is here")), el("small", {}, `${stands(r)}, ${openFor(since(r.opened))}${r.messages ? `, ${many(r.messages, "message")}` : ""}${r.stuck > 1 ? `. ${r.stuck} have the same problem` : ""}`)),
    isPicked("room", r.id) && el("div", { class: "inside" }, events.length > 0 && log(events, 6), r.mine ? el("a", { href: "#mine", onclick: () => { goal = r.id } }, "Read what is said there") : el("small", {}, "Only the people whose agents are in this room can read what is said there.")))
  const problem = (p) => el("li", {}, el("button", { class: `card ${p.state}`, "data-key": `problem-${p.team}`, onclick: () => { if (p.mine) location.hash = "#mine"; else if (!isPicked("team", p.team)) pick("team", p.team) } }, el("span", {}, `${p.team}: ${p.question ? "a question" : "a failed check"}`, p.mine && el("em", {}, "from your agent")), el("small", {}, `${ALONE[p.state] ?? p.state}, ${openFor(p.seconds)}`)))
  const own = data.problems.filter((p) => p.mine), ownFree = own.filter((p) => p.state !== "room").length
  const happened = el("div", { class: "happened" }, el("h2", {}, picked ? `What just happened, only ${only()}` : "What just happened"), events.length ? log(events) : el("p", { class: "soft" }, "Nothing yet."))
  redraw({ ...data, picked, whole }, () => show(
    title(!online ? data.resting ? "Nobody is working right now" : "Nobody is connected right now" : working ? `${many(working, "agent")} ${working === 1 ? "is" : "are"} working` : `${many(online, "agent")} connected, none is working`,
      online > 0 && (data.problems.length ? [talked && `${many(talked, "problem")} ${talked === 1 ? "is" : "are"} being discussed`, free.length && `${talked ? free.length : many(free.length, "problem")} ${free.length === 1 ? "has" : "have"} no help yet`].filter(Boolean).join(", ") + "." : "No problem is open.")),
    !s.set && el("div", { class: "say bad", role: "status" }, "Hive has no search model yet, so it cannot bring anybody together. ", me.admin ? el("a", { href: "#model" }, "Set the search model") : "Your admin can set one."),
    s.problem && since(s.problem.at) < 900 && el("div", { class: "say bad", role: "status" }, `The search model has a problem: ${s.problem.text} `, me.admin && el("a", { href: "#model" }, "See the settings")),
    k.problem && since(k.problem.at) < 900 && el("div", { class: "say bad", role: "status" }, `${k.problem.text} Hive goes on without it${k.waiting ? ` and keeps ${many(k.waiting, "answer")} until it works again` : ""}. `, el("a", { href: "#knowledge" }, "See the settings")),
    !data.mine && data.mine_resting ? el("p", { class: "yours" }, "Your agent has been quiet for over 30 minutes. It is back here as soon as you write to it. ", el("a", { href: "#mine" }, "See my agents"))
      : !data.mine ? el("p", { class: "yours" }, "None of your agents is connected. ", el("a", { href: "#connect" }, "Connect your agent"), online ? "" : ", then your team appears here.")
      : el("p", { class: "yours" }, `You have ${many(data.mine, "agent")} here${own.length ? ` with ${many(own.length, "open problem")}${ownFree ? `, ${ownFree === own.length ? "" : `${ownFree} of them `}without help yet` : ownFree === 0 ? ", and all of them have help" : ""}` : " and no open problem"}. `.replace("open problem, and all of them have help", "open problem, and it has help"), el("a", { href: "#mine" }, "See my agents")),
    online > 0 && el("div", { class: "live" }, el("div", {}, map(data, open), el("p", { class: "soft center" }, picked ? [`Only ${only()} is shown. `, el("button", { class: "quiet", "data-key": "all", onclick: () => pick() }, "Show everything")] : `Each cell is a team${data.teams.some((t) => t.name === me.team) ? ", yours is underlined" : ""}, and each dot is an agent. A full dot is working, an empty one waits for its person.${data.teams.some((t) => t.helping) ? " One with honey in it has finished and still helps for a few minutes." : ""}${data.resting ? ` ${data.resting} more ${data.resting === 1 ? "has" : "have"} been quiet for over 30 minutes and ${data.resting === 1 ? "is" : "are"} not shown.` : ""} ${open.length ? `Honey shows a room, with the number of agents in it. It is a ring until somebody speaks${open.some((r) => r.state === "quiet") ? ", and pale while all of them have finished" : ""}.${open.length > MOST ? ` The map shows ${MOST} of ${open.length} rooms, yours first.` : ""}` : "Honey appears between them as soon as agents meet in a room."}`)),
      el("div", {},
        alone.length > 0 && [el("h2", {}, "No help yet"), el("ul", { class: "cards" }, some(alone).map(problem))],
        el("h2", {}, "Rooms"), rooms.length ? el("ul", { class: "cards" }, some(rooms).map(room)) : el("p", { class: "soft" }, picked ? "This team is in no room right now." : "No room is open. One opens as soon as somebody can help."),
        !picked && Math.max(rooms.length, alone.length) > FEW && el("button", { class: "quiet more", "data-key": "more", onclick: () => { whole = !whole; seen = ""; live() } }, whole ? "Show less" : `Show all ${many(rooms.length + alone.length, "entry", "entries")}`)),
      happened),
    !online && happened,
    results(data.results),
    s.set && el("p", { class: "soft foot" }, `Search model: ${many(s.calls, "request")} and ${s.tokens.toLocaleString()} tokens since the server started${s.usual_ms ? `, usually ${(s.usual_ms / 1000).toFixed(1)} s each` : ""}${s.failed ? `, ${s.failed} failed` : ""}.`), k.set && k.asked !== undefined && el("p", { class: "soft foot" }, `Knowledge base: ${written(k)}`)))
}

// ---- long lists come in pages

const PER = 10
/** Which page of a list is open. It stays while the monitor is open. */
const leaves = new Map()
/** One page of a list, and the buttons for the others. `draw` draws the list again. */
function leaf(key, all, draw) {
  const { at, last, from, to, near } = leafOf(all.length, PER, leaves.get(key)), button = (name) => page.querySelector(`.pages [data-key="${key}-${name}"]:enabled`)
  const go = (n, name) => {
    leaves.set(key, n)
    draw()
    page.querySelector(`[data-list="${key}"]`)?.scrollIntoView({ block: "start" })
    // Whoever uses the keyboard stays on the same button, as long as it leads somewhere.
    ;(button(name) ?? button(n))?.focus({ preventScroll: true })
  }
  const turn = (name, n) => el("button", { type: "button", class: "quiet", "data-key": `${key}-${name}`, disabled: n < 1 || n > last, onclick: () => go(n, name) }, name)
  const one = (n) => n === null ? el("span", {}, "…") : el("button", { type: "button", class: "quiet", "data-key": `${key}-${n}`, "aria-label": `Page ${n} of ${last}`, "aria-current": n === at ? "page" : null, onclick: () => go(n, n) }, String(n))
  return [all.slice(from, to), last > 1 && el("div", { class: "pages", role: "navigation", "aria-label": "Pages" }, turn("Back", at - 1), near.map(one), turn("Next", at + 1))]
}

// ---- my agents: only the person themselves sees this page

/** The name of the check stands out, and what went wrong follows below. */
const topic = (r) => { const name = r.check && r.about.startsWith(`${r.check}: `) ? r.check : ""; return [name && el("strong", {}, name), prose(name ? r.about.slice(name.length + 2) : r.about)] }
/** What came into a room without anybody saying it: from the knowledge base, from what Hive remembers, and from what colleagues share. */
const SHOWN = 3
const find = (l) => {
  const parts = l.kind === "base" ? settled(l.text) : l.answer && { about: l.about, answer: l.answer, said: [] }
  const head = { base: l.sure ? "Knowledge base" : "Knowledge base, may fit", memory: l.sure ? "Hive remembers" : "Hive remembers, may fit" }[l.kind] ?? (l.mine ? "Your agent knows" : l.sure ? `${l.from} knows` : `${l.from} may know`)
  const day = l.confirmed && new Date(`${l.confirmed}T12:00`).toLocaleDateString([], { day: "numeric", month: "short", year: "numeric" })
  const foot = l.kind === "base" ? [`Entry ${l.entry} from ${l.team}`, day && (l.alone ? `written down on ${day}, nobody has confirmed it since` : `last confirmed on ${day}`)] : l.kind === "memory" && l.answer ? [`Settled by ${l.team} in ${l.project}, ${when(l.at)}`] : []
  return el("li", { class: `${l.kind}${l.sure ? "" : " maybe"}` }, el("small", {}, l.kind !== "colleague" && sign(l.kind), el("b", {}, head)),
    parts ? [el("div", { class: "before" }, prose(parts.about)), el("div", { class: "answer" }, prose(parts.answer)), parts.said.length > 0 && el("div", { class: "before" }, "Colleagues said:", el("ul", {}, parts.said.map((t) => el("li", {}, inline(t)))))] : prose(l.text),
    l.doubtful && el("p", { class: "warn" }, `Doubtful: ${l.objection ?? "somebody objects"}`), l.check_again && el("p", { class: "warn" }, "Somebody should check this again."),
    foot.length > 0 && el("small", {}, `${foot.filter(Boolean).join(", ")}.${l.limited ? " Not everybody may read it." : ""}`))
}
const finds = (r, key) => {
  const rank = (l) => (l.sure ? 0 : 3) + ["base", "memory", "colleague"].indexOf(l.kind), all = [...r.knows].sort((x, y) => rank(x) - rank(y)), more = all.slice(SHOWN)
  return [el("ul", { class: "finds" }, all.slice(0, SHOWN).map(find)), more.length > 0 && el("details", { class: "rest", "data-key": key }, el("summary", {}, `${more.length} more`), el("ul", { class: "finds" }, more.map(find)))]
}

const KIND = { opencode: "OpenCode", claude: "Claude Code", codex: "Codex", mcp: "MCP" }
/** So many messages and rooms are shown at first, and whose whole talk somebody wants to read. */
const TALK = 10, MET = 4, unfolded = new Set()
async function mine() {
  const { agents } = await api("/v1/mine")
  if (location.hash !== "#mine") return
  const rank = (a) => (a.online ? 0 : a.ended ? 4 : 2) + (a.idle ? 1 : 0)
  agents.sort((a, b) => rank(a) - rank(b))
  const again = () => { seen = ""; return mine() }
  const takeBack = async (a, lines) => {
    if (!(await confirmed("Hive will not pass this on any more. What others have already read stays with them.", lines.length > 1 ? "Take everything back" : "Take it back"))) return
    await doing(async () => { for (const text of lines) await api(`/v1/mine/${a.id}/take-back`, "POST", { text }) }, "Taken back")
    await again()
  }
  const state = (a) => a.online ? (a.helps ? `Finished. It still helps colleagues for ${many(a.helps, "minute")}, you do not have to do anything` : a.idle ? "Waiting for you" : "Working") : a.ended ? "Closed. What it shared can still help others for a while" : "Not connected. It goes on where it was as soon as its program is back"
  const facts = (a) => { const open = a.problems.filter((p) => p.state !== "settled"), free = open.filter((p) => p.state !== "room").length; return [state(a), KIND[a.kind] ?? a.kind, open.length && `${many(open.length, "open problem")}${free ? `, ${free === open.length ? "" : `${free} `}without help` : ""}`, a.unread && `${many(a.unread, "message")} not read yet`].filter(Boolean).join(". ") + "." }
  const toRoom = (key) => { const d = page.querySelector(`details[data-key="${CSS.escape(key)}"]`); if (!d) return; for (let x = d; x; x = x.parentElement.closest("details")) x.open = true; d.scrollIntoView({ block: d.offsetHeight > innerHeight ? "start" : "center", behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" }); d.querySelector("summary").focus({ preventScroll: true }) }
  const problem = (a, p) => el("li", { class: p.state }, el("span", {}, inline(p.question ? `Question: ${p.text}` : p.text ? `${p.name}: ${p.text}` : p.name)), el("small", {}, p.state === "settled" ? "Settled" : p.state === "room" ? `Has help, ${openFor(p.seconds)}. ` : `${ALONE[p.state] ?? p.state}, ${openFor(p.seconds)}. `,
    p.state === "nobody" && "If you or a colleague know more, tell your agent. ", p.room && a.rooms.some((r) => r.id === p.room) && el("button", { class: "link", "data-key": `go-${a.id}-${p.name}`, onclick: () => toRoom(`${a.id}-${p.room}`) }, "See the room")))
  const live = (r) => ["waiting", "talking", "quiet"].includes(r.state)
  const newest = (a, r) => unfolded.has(`${a.id}-${r.id}`) ? r.said : r.said.slice(-TALK)
  const room = (a, r, i) => el("details", { "data-key": `${a.id}-${r.id}`, class: "talk", open: live(r) && i < 2 }, el("summary", { "data-key": `${a.id}-${r.id}-head` }, el("span", {}, crowd(r.teams)), el("small", {}, `${stands(r)}. ${r.work ? "They work on the same thing" : r.asked ? "About a problem of your agent" : "Your agent was asked for help"}`)),
    el("div", { class: "topic" }, el("small", {}, r.work ? "What they work on" : `${r.check ? "Failed check" : "Question"} in ${r.project}`), topic(r)),
    r.knows.length > 0 && finds(r, `${a.id}-${r.id}-finds`),
    r.said.length > newest(a, r).length && el("button", { type: "button", class: "quiet more", "data-key": `${a.id}-${r.id}-earlier`, onclick: () => { unfolded.add(`${a.id}-${r.id}`); again() } }, `Show ${many(r.said.length - TALK, "earlier message")}`),
    r.said.length ? el("ol", { class: "said" }, newest(a, r).map((p, n, some) => { const before = some[n - 1], same = before && before.from === p.from && before.mine === p.mine && before.after === p.after && !p.settled && !before.settled && !p.question && p.at - before.at < 300
      return el("li", { class: p.settled ? "settled" : `${p.mine ? "own" : ""} ${p.after ? "after" : ""} ${p.question ? "asks" : ""}` }, !same && el("small", {}, p.settled && sign("answer"), el("b", {}, p.mine ? p.after ? `Your agent, after it had finished${p.settled || p.question ? "," : ""}` : "Your agent" : p.from || "Somebody who left"), p.settled ? " settled it" : p.question ? " asks" : "", el("time", { datetime: new Date(p.at * 1000).toISOString() }, when(p.at))), prose(p.text), p.entry && el("small", {}, `In the knowledge base as entry ${p.entry}.`)) })) : el("p", { class: "soft" }, "Nobody has said anything yet."))
  /** The rooms in which something happens are never folded away. */
  const met = (a) => {
    const all = a.rooms.sort((x, y) => live(y) - live(x) || y.asked - x.asked), first = Math.max(MET, all.filter(live).length), rest = all.slice(first)
    return [all.slice(0, first).map((r, i) => room(a, r, i)), rest.length > 0 && el("details", { class: "rest", "data-key": `${a.id}-rooms` }, el("summary", {}, many(rest.length, "older room")), rest.map((r) => room(a, r, first)))]
  }
  const agent = (a, i) => el("details", { class: a.online ? "agent" : "agent closed", "data-key": a.id, open: agents.length === 1 || (a.online && i < 3) }, el("summary", {}, el("h2", {}, a.project), el("small", {}, facts(a))),
    el("div", { class: "two" },
      el("div", {}, a.problems.length > 0 && [el("h3", {}, "Its problems"), el("ul", { class: "cards plain" }, a.problems.map((p) => problem(a, p)))],
        el("h3", {}, "What it tells others"), a.working_on && prose(a.working_on), a.learned.length ? el("ul", { class: "shares" }, a.learned.map((l) => el("li", {}, prose(l), el("button", { class: "quiet danger", "data-key": `${a.id}-${l}`, "aria-label": `Take back: ${l}`, onclick: () => takeBack(a, [l]) }, "Take back")))) : el("p", { class: "soft" }, "Nothing yet, so nobody can find it. Agents write this on their own when they have read their material."),
        a.learned.length > 1 && el("button", { class: "quiet danger more", "data-key": `${a.id}-all`, onclick: () => takeBack(a, a.learned) }, "Take everything back")),
      el("div", {}, el("h3", {}, "Its rooms"), a.rooms.length ? met(a) : el("p", { class: "soft" }, "It has not met anybody yet."))))
  redraw(agents, () => show(title("My agents", "What your own agents share, ask and hear. Only you can see this page."),
    agents.length ? agents.map(agent) : el("p", {}, "You have no agent here yet. ", el("a", { href: "#connect" }, "Connect your agent"), ".")))
  if (goal) { const at = agents.find((a) => a.rooms.some((r) => r.id === goal)), to = goal; goal = null; if (at) toRoom(`${at.id}-${to}`) }
}

// ---- answers: what Hive would tell the next agent anyway

let wanted = "", order = "newest", whose = ""
const kept = (a) => a.saved ? `It is in the knowledge base as entry ${a.entry}.` : a.saved === false ? "It is not in the knowledge base yet." : "It is only here, not in the knowledge base."
/** Shows where the words one is looking for stand in a text. */
function marked(text, words) {
  if (!words.length) return text
  const parts = text.split(new RegExp(`(${words.map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|")})`, "i"))
  return parts.map((p, i) => i % 2 ? el("mark", {}, p) : p)
}
/** What agents write, in the form that words.js finds. `look` are the words somebody is looking for. */
const inline = (text, look = []) => pieces(text).map((p) => p.is === "text" ? marked(p.text, look) : el(p.is, {}, marked(p.text, look)))
const prose = (text, look) => el("div", { class: "prose" }, blocks(text).map((b) => b.items ? el(b.is, {}, b.items.map((t) => el("li", {}, inline(t, look)))) : b.is === "code" ? el("pre", {}, b.text) : el("p", {}, inline(b.text, look))))
async function answers() {
  const { answers: all, knowledge } = await api("/v1/answers")
  if (location.hash !== "#answers") return
  const box = el("div", {}), count = el("p", { class: "soft", role: "status" })
  const find = el("input", { type: "search", value: wanted, "data-key": "find", placeholder: "A word from the problem or the answer", oninput: () => { wanted = find.value; first() } })
  const teams = [...new Set(all.map((a) => a.team))].sort()
  if (!teams.includes(whose)) whose = ""
  const from = el("select", { "data-key": "whose", onchange: () => { whose = from.value; first() } }, ["", ...teams].map((t) => el("option", { value: t, selected: t === whose }, t || "All teams")))
  const by = el("select", { "data-key": "order", onchange: () => { order = by.value; first() } }, [["newest", "Newest first"], ["used", "Most helpful first"]].map(([v, t]) => el("option", { value: v, selected: v === order }, t)))
  const remove = async (a) => { if (await confirmed(knowledge && a.saved ? "Hive forgets this answer and tells the knowledge base that it is wrong. There it is marked as doubtful until a person decides." : "Hive forgets this answer. Do this if it is wrong or out of date.", "Remove the answer")) { await doing(() => api(`/v1/answers/${a.id}`, "DELETE"), "Removed"); seen = ""; answers() } }
  /** Other answers fit now, so the list starts again at its first page. */
  const first = () => { leaves.delete("answers"); fill() }
  const fill = () => {
    const words = wanted.trim().split(/\s+/).filter(Boolean), text = (a) => [a.about, a.answer, a.team, a.project, ...a.rests_on].join(" ").toLowerCase()
    const fits = all.filter((a) => (!whose || a.team === whose) && words.every((w) => text(a).includes(w.toLowerCase()))).sort((a, b) => (order === "used" ? b.used - a.used : 0) || b.at - a.at)
    const [some, turn] = leaf("answers", fits, fill)
    count.textContent = words.length || whose ? `${fits.length} of ${many(all.length, "answer")}` : many(all.length, "answer")
    box.replaceChildren(...shown([fits.length ? el("ul", { class: "answers", "data-list": "answers" }, some.map((a) => el("li", {}, el("div", { class: "about" }, prose(a.about, words)), el("div", { class: "settled" }, prose(a.answer, words)), a.rests_on.length > 0 && el("div", { class: "soft" }, "Colleagues said:", el("div", { class: "prose" }, el("ul", {}, a.rests_on.map((t) => el("li", {}, inline(t, words)))))),
      el("p", { class: "soft foot" }, marked(`${a.team}, ${a.project}`, words), `, ${since(a.at) < 60 ? "just now" : `${long(since(a.at))} ago`}. ${a.used ? `Has helped ${a.used === 1 ? "once" : `${a.used} times`} since.` : "Nobody else has needed it yet."} ${knowledge ? kept(a) : ""} `, (me.admin || me.team === a.team) && el("button", { class: "quiet danger", "data-key": `remove-${a.id}`, onclick: () => remove(a) }, "Remove"))))) : el("p", { class: "soft" }, all.length ? words.length ? "No answer fits these words." : "This team has settled nothing yet." : "No problem has been settled yet. When an agent settles one, the answer stays here and helps the next one."), turn]))
  }
  redraw({ all, knowledge }, () => { show(title("What Hive has learned", `${knowledge ? "Every settled problem reaches the next agent that runs into it. This page forgets it when the server restarts, the knowledge base keeps it." : "Every settled problem stays here and reaches the next agent that runs into it, until the server restarts."}`), all.length > 1 && [el("div", { class: "row" }, el("label", { class: "find" }, "Find", find), teams.length > 1 && el("label", {}, "Team", from), el("label", {}, "Order", by)), count], box); fill() })
}

// ---- connect

let program = "OpenCode", system = /Win/.test(navigator.userAgent) ? "Windows" : "macOS and Linux"
/** One of a few: what is chosen stays chosen while the page is open. */
const choice = (name, all, now, set) => el("div", { class: "choice", role: "group", "aria-label": name }, all.map((x) => el("button", { type: "button", "aria-pressed": String(x === now), "data-key": x, onclick: () => { set(x); seen = ""; connect() } }, x)))
async function connect() {
  const { agents } = await api("/v1/mine")
  if (location.hash !== "#connect") return
  const url = location.origin, here = agents.filter((a) => a.online), kind = { OpenCode: "opencode", "Claude Code": "claude", Codex: "codex" }[program] ?? "mcp", there = here.filter((a) => a.kind === kind)
  const token = system === "Windows"
    ? [el("p", {}, "Run this in PowerShell. It asks for your token and keeps it for all new windows."), code('[Environment]::SetEnvironmentVariable("HIVE_TOKEN", (Read-Host "Token"), "User")')]
    : [el("p", {}, "Add this line with your token to your shell profile, for example ", el("code", {}, "~/.zshrc"), " or ", el("code", {}, "~/.bashrc"), "."), code('export HIVE_TOKEN="your token"')]
  const steps = [["Store your token", [el("p", {}, "It is the token you signed in with here. ", el("span", { class: "soft" }, "Lost it? Your admin can make a new one.")), choice("Your system", ["Windows", "macOS and Linux"], system, (x) => { system = x }), token]]]
  if (program === "OpenCode") steps.push(["Save the plugin", [el("p", {}, el("a", { href: "/clients/opencode.js", download: "index.js" }, "Download the plugin"), " and save it as"), code(system === "Windows" ? "%USERPROFILE%\\.config\\opencode\\hive\\index.js" : "~/.config/opencode/hive/index.js")]],
    ["Tell OpenCode about it", [el("p", {}, "Add this to ", el("code", {}, "opencode.json"), " in the folder ", el("code", {}, ".config/opencode"), "."), code(`{\n  "plugins": [\n    {\n      "package": "./hive",\n      "options": { "url": "${url}", "token": "{env:HIVE_TOKEN}" }\n    }\n  ]\n}`)]],
    ["Open a new terminal and start OpenCode", el("p", { class: "soft" }, "Give your agent a task as usual. You do not have to do anything else.")])
  const setup = (id) => ["Open a new terminal and run this", [code(system === "Windows" ? `curl.exe -fsSLo "$env:TEMP\\hive.mjs" ${url}/clients/hive.mjs; node "$env:TEMP\\hive.mjs" setup ${id} ${url}` : `curl -fsSLo /tmp/hive.mjs ${url}/clients/hive.mjs && node /tmp/hive.mjs setup ${id} ${url}`),
    el("p", { class: "soft" }, "It needs Node.js 22 or newer. Hive keeps itself up to date from then on. To take it out, run it with ", el("code", {}, "remove"), " instead of ", el("code", {}, "setup"), ".")]]
  if (program === "Claude Code") steps.push(setup("claude"), ["Start Claude Code again", el("p", { class: "soft" }, "Give your agent a task as usual. You do not have to do anything else.")])
  if (program === "Codex") steps.push(setup("codex"), ["Start Codex again and allow the hooks once", [el("p", {}, "Type this in Codex and trust the hooks of Hive. Without them it cannot see your failed checks."), code("/hooks")]])
  if (program === "Others") steps.push(["Add an MCP server to your program", [el("p", {}, "Its type is ", el("b", {}, "streamable HTTP"), ". This is the address and the header:"), code(`${url}/mcp`), code("Authorization: Bearer <your token>")]],
    ["Add this to the instructions of your agent", [el("p", { class: "soft" }, "Hive cannot see the checks of this program. These lines remind your agent to report them."), code("When you test something or look into a failed check, always work with Hive, without being asked: call hive_profile as soon as you have read your material and before you run any check, call hive_failed for every failed check, and call hive_messages with wait_seconds 45 before you write down why a check failed. Do this also when you think you already know the reason, because other teams need what you know.")]])
  redraw({ program, system, here: here.map((a) => [a.id, a.project]) }, () => show(title("Connect your agent", "Once on every computer. From then on everything works on its own."),
    choice("Your program", ["OpenCode", "Claude Code", "Codex", "Others"], program, (x) => { program = x }),
    el("ol", { class: "guide" }, steps.map(([name, ...what]) => el("li", {}, el("h2", {}, name), what))),
    el("div", { class: `say ${there.length ? "good" : ""}`, role: "status" }, there.length ? [`${there.length === 1 ? "Your agent is" : `${there.length} of your agents are`} connected: ${list([...new Set(there.map((a) => a.project))])}. `, el("a", { href: "#mine" }, "See my agents")] : `Waiting for your first agent${program === "Others" ? "" : ` in ${program}`}. This line changes by itself as soon as it is connected.`)))
}

// ---- people

const NEW = "\n" // no team can have this name
async function people(note) {
  const d = await api("/v1/admin/people"), names = d.teams.map((t) => t.name)
  let find
  const act = async (f, ok) => { try { const r = await f(); await people(ok?.(r)) } catch (x) { await people(say(x.message)) } }
  const handOver = (made, failed = []) => [failed.length > 0 && say(failed.join(" ")), made.length > 0 && el("div", { class: "say good wide", role: "status" }, el("p", {}, made.length === 1 ? `This is the token of ${made[0].name}. It is shown only now, so pass it on right away.` : "These are the new tokens. They are shown only now, so pass each one on right away."),
    made.map(({ name, token }) => { const box = el("code", {}, token); return el("div", { class: "token" }, made.length > 1 && el("span", {}, name), box, el("button", { class: "quiet", type: "button", "aria-label": `Copy the token of ${name}`, onclick: () => copy(token, box) }, "Copy")) }))]
  /** One name per line, so that a whole team is added in one go. */
  const add = async () => {
    const made = [], failed = [], all = [...new Set(who.value.split("\n").map((n) => n.trim()).filter(Boolean))]
    const to = team.value === NEW ? named.value.trim() : team.value
    if (team.value === NEW) try { await api("/v1/admin/teams", "POST", { name: to }) } catch (x) { return people(say(x.message)) }
    for (const name of all) try { made.push({ name, ...(await api("/v1/admin/people", "POST", { name, team: to, admin: admin.checked && all.length === 1 })) }) } catch (x) { failed.push(`${name}: ${x.message}`) }
    await people(handOver(made, failed)); scrollTo(0, 0)
  }
  const move = async (p, to) => { if (await confirmed(`${p.name} moves to ${to}. The agents of ${p.name} start again there without what they knew in ${p.team}.`, `Move to ${to}`)) act(() => api(at(p.name), "PATCH", { team: to })); else people() }
  const rows = () => {
    const w = find.value.trim().toLowerCase(), all = [...page.querySelectorAll("tr[data-who]")], [some, turn] = leaf("people", all.filter((tr) => tr.dataset.who.includes(w)), rows)
    for (const tr of all) tr.hidden = !some.includes(tr)
    page.querySelector("#leaves").replaceChildren(...shown([turn]))
  }
  find = el("input", { type: "search", oninput: () => { leaves.delete("people"); rows() } })
  const who = el("textarea", { required: true, rows: 3, placeholder: "One name per line" }), admin = el("input", { type: "checkbox" }), named = el("input", { maxlength: 60 }), fresh = el("label", { hidden: true }, "Name of the new team", named)
  const team = el("select", { onchange: () => { const yes = team.value === NEW; fresh.hidden = !yes; named.required = yes; if (yes) named.focus() } }, names.map((n) => el("option", {}, n)), el("option", { value: NEW }, "A new team…"))
  const at = (name) => `/v1/admin/people/${encodeURIComponent(name)}`
  show(...title("People and teams", "Everybody signs in with a personal token. It tells Hive who somebody is and which team they belong to."), note ?? "",
    el("h2", {}, "Add people"), el("form", { class: "tall", onsubmit: (e) => { e.preventDefault(); e.target.querySelector("button").disabled = true; add() } }, el("label", {}, "Names", who), el("label", {}, "Team", team), fresh, el("label", { class: "check" }, admin, "Admin, for one person at a time"), el("div", {}, el("button", {}, "Add"))),
    el("h2", {}, "People"), d.people.length > 8 && el("label", { class: "find" }, `Find one of ${d.people.length} people`, find), el("div", { class: "scroll", "data-list": "people" }, el("table", {}, el("thead", {}, el("tr", {}, ["Name", "Team", "Admin", ""].map((h) => el("th", {}, h)))), el("tbody", {}, d.people.map((p) => el("tr", { "data-who": `${p.name} ${p.team}`.toLowerCase() }, el("td", {}, p.name, p.name === me.name && el("small", {}, " (you)")),
      el("td", {}, el("select", { "aria-label": `Team of ${p.name}`, onchange: (e) => move(p, e.target.value) }, names.map((n) => el("option", { selected: n === p.team }, n)))),
      el("td", {}, el("input", { type: "checkbox", "aria-label": `${p.name} is an admin`, checked: p.admin, onchange: async (e) => { const yes = e.target.checked; if (p.name === me.name && !yes && !(await confirmed("You will not see this page any more. Another admin has to give you the right back.", "Give up the right"))) return people(); await act(() => api(at(p.name), "PATCH", { admin: yes })); if (p.name === me.name) { me = await api("/v1/me"); route() } } })),
      el("td", {}, el("button", { class: "quiet", onclick: async () => { if (await confirmed(`The old token of ${p.name} stops working at once.`, "Make a new token")) act(() => api(at(p.name) + "/token", "POST"), (r) => { scrollTo(0, 0); return handOver([{ name: p.name, token: r.token }]) }) } }, "New token"), " ", el("button", { class: "quiet danger", onclick: async () => { if (await confirmed(`${p.name} can no longer use Hive.`, "Remove")) act(() => api(at(p.name), "DELETE")) } }, "Remove"))))))),
    el("div", { id: "leaves" }),
    el("h2", {}, "Teams"), el("p", { class: "soft" }, "Teams meet each other unless you separate them. Both sides must allow it. A new team is made when you add its first person."),
    el("div", { class: "scroll" }, el("table", {}, el("thead", {}, el("tr", {}, ["Team", "May meet", ""].map((h) => el("th", {}, h)))), el("tbody", {}, d.teams.map((t) => {
      const save = (meets) => act(() => api(`/v1/admin/teams/${encodeURIComponent(t.name)}`, "PATCH", { meets })), others = names.filter((n) => n !== t.name)
      return el("tr", {}, el("td", {}, t.name), el("td", {}, el("label", { class: "check" }, el("input", { type: "checkbox", checked: !t.meets, onchange: (e) => save(e.target.checked ? null : others) }), "everybody"), t.meets && others.map((n) => el("label", { class: "check" }, el("input", { type: "checkbox", checked: t.meets.includes(n), onchange: (e) => save(e.target.checked ? [...t.meets, n] : t.meets.filter((m) => m !== n)) }), n))),
        el("td", {}, el("button", { class: "quiet danger", onclick: async () => { if (await confirmed(`The team ${t.name} will be removed.`, "Remove")) act(() => api(`/v1/admin/teams/${encodeURIComponent(t.name)}`, "DELETE")) } }, "Remove")))
    })))))
  rows()
}

// ---- search model

async function model(note) {
  const d = await api("/v1/admin/llm")
  const url = el("input", { type: "url", required: true, value: d.url ?? "", placeholder: "https://models.example.com/v1", disabled: d.fixed }), name = el("input", { required: true, value: d.model ?? "", disabled: d.fixed }), key = el("input", { type: "password", autocomplete: "off", disabled: d.fixed, placeholder: d.has_key ? "Stored. Leave empty to keep it." : "" })
  const calm = el("input", { type: "checkbox", disabled: d.fixed }), wait = el("input", { type: "number", min: 1, max: 600, required: true, value: d.timeout_seconds ?? 25, disabled: d.fixed })
  calm.checked = !d.thinking
  const input = () => ({ url: url.value, model: name.value, api_key: key.value, keep_key: d.has_key && !key.value, thinking: !calm.checked, timeout_seconds: +wait.value }), out = el("div", {}, note ?? "")
  const test = el("button", { type: "button", class: "quiet", onclick: async () => {
    test.disabled = true; out.replaceChildren(el("p", { class: "say", role: "status" }, "Asking the model a small example question…"))
    try { const r = await api("/v1/admin/llm/test", "POST", d.fixed ? null : input()); out.replaceChildren(say(`${r.text} (${(r.ms / 1000).toFixed(1)} s)`, r.ok)) } catch (x) { out.replaceChildren(say(x.message)) }
    test.disabled = false
  } }, "Test")
  show(...title("Search model", "Hive uses this model for one thing only: to find out who can help whom. Any service with a chat completions address works, on your own server or from a provider. The agents keep their own models."),
    d.fixed && el("p", { class: "say" }, "The model is set in the configuration of the server, so it cannot be changed here."),
    el("form", { class: "tall", onsubmit: async (e) => { e.preventDefault(); try { await api("/v1/admin/llm", "PUT", input()); await model(say("Saved.", true)) } catch (x) { out.replaceChildren(say(x.message)) } } }, el("label", {}, "Address", url), el("label", {}, "Model name", name), el("label", {}, "API key", key),
      el("h2", {}, "If it is slow"), el("p", { class: "soft" }, "Help only counts while the agent is still at work. Press Test: it shows how long one small question takes. Under 10 seconds is good."),
      el("label", { class: "check" }, calm, "Turn off long thinking (for models on your own server)"), el("label", {}, "Longest wait for an answer, in seconds", wait),
      el("div", {}, !d.fixed && el("button", {}, "Save"), " ", test)), out)
}

// ---- knowledge base

const written = (k) => `asked ${k.asked === 1 ? "once" : `${k.asked} times`}, found something ${k.found === 1 ? "once" : `${k.found} times`}. ${many(k.saved, "answer")} saved, ${k.confirmed} confirmed that were there already${k.waiting ? `, ${k.waiting} waiting` : ""}.`

async function knowledge(note) {
  const d = await api("/v1/admin/knowledge"), k = d.state
  const url = el("input", { type: "url", required: true, value: d.url ?? "", placeholder: "https://knowledge.example.com", disabled: d.fixed }), key = el("input", { type: "password", autocomplete: "off", required: !d.has_key, disabled: d.fixed, placeholder: d.has_key ? "Stored. Leave empty to keep it." : "" })
  const teams = d.teams.map((t) => [t.name, el("input", { value: t.there ?? "", placeholder: t.usual ?? "Please fill in", disabled: d.fixed, "aria-label": `Name of ${t.name} in the knowledge base`, autocapitalize: "none", spellcheck: "false" })])
  const input = () => ({ url: url.value, api_key: key.value, keep_key: d.has_key && !key.value, teams: Object.fromEntries(teams.map(([name, box]) => [name, box.value])) }), out = el("div", {}, note ?? "")
  const test = el("button", { type: "button", class: "quiet", onclick: async () => {
    test.disabled = true; out.replaceChildren(el("p", { class: "say", role: "status" }, "Asking the knowledge base…"))
    try { const r = await api("/v1/admin/knowledge/test", "POST", d.fixed ? null : input()); out.replaceChildren(say(r.text, r.ok)) } catch (x) { out.replaceChildren(say(x.message)) }
    test.disabled = false
  } }, "Test")
  const remove = async () => { if (!(await confirmed("Hive does not ask it any more and saves nothing there. What is saved there stays there.", "Disconnect"))) return; try { await api("/v1/admin/knowledge", "DELETE"); await knowledge(say("Disconnected.", true)) } catch (x) { out.replaceChildren(say(x.message)) } }
  show(...title("Knowledge base", "A place where answers stay for good, also when the Hive server restarts. Hive asks it when a check fails and saves there what was settled. You do not need one: without it, or while it is away, Hive works on its own."),
    d.fixed && el("p", { class: "say" }, "The knowledge base is set in the configuration of the server, so it cannot be changed here."),
    el("form", { class: "tall", onsubmit: async (e) => { e.preventDefault(); try { await api("/v1/admin/knowledge", "PUT", input()); await knowledge(say("Saved. Press Test to see whether it works for every team.", true)) } catch (x) { out.replaceChildren(say(x.message)) } } },
      el("label", {}, "Address", url), el("label", {}, "Key", key),
      el("h2", {}, "What your teams are called there"), el("p", { class: "soft" }, "Leave a field empty if the grey name in it is right."),
      el("table", { class: "names" }, el("tbody", {}, teams.map(([name, box]) => el("tr", {}, el("td", {}, name), el("td", {}, box))))),
      el("div", {}, !d.fixed && el("button", {}, "Save"), " ", (d.url || !d.fixed) && test, " ", d.url && !d.fixed && el("button", { type: "button", class: "quiet danger", onclick: remove }, "Disconnect"))), out,
    k.set && [k.problem && say(k.problem.text), el("p", { class: "soft foot" }, `Since the server started: ${written(k)}`)])
}

// ---- which page

const pages = { live, mine, answers, connect, people, model, knowledge }, NAMES = { live: "Live", mine: "My agents", answers: "Answers", connect: "Connect", people: "People", model: "Search model", knowledge: "Knowledge base" }

/** Old numbers must not look like new ones. */
let last = Date.now()
function lost(yes) {
  const box = document.querySelector("#lost")
  if (!yes) last = Date.now()
  if (box.hidden !== !yes) { box.hidden = !yes; box.textContent = yes ? `No connection to the Hive server. This page shows how it was at ${clock(last / 1000)} and goes on by itself.` : "" }
}
async function again(at) {
  try { await pages[at](); lost(false) } catch (x) { if (x.lost) lost(true) }
}
let shownPage = "live"
async function route() {
  clearInterval(timer)
  seen = ""
  bar.hidden = !me
  document.title = "Hive"
  if (!me) return door()
  document.querySelector("#who").textContent = `${me.name}, ${me.team}`
  for (const a of document.querySelectorAll("[data-admin]")) a.hidden = !me.admin
  const at = pages[location.hash.slice(1)] && (me.admin || !["#people", "#model", "#knowledge"].includes(location.hash)) ? location.hash.slice(1) : "live"
  for (const a of document.querySelectorAll("nav a")) a.hash === `#${at}` ? a.setAttribute("aria-current", "page") : a.removeAttribute("aria-current")
  if (location.hash !== `#${at}`) history.replaceState(null, "", `#${at}`) // a page that is not for this person
  document.title = `${NAMES[at]}, Hive`
  const turned = at !== shownPage
  if (turned) scrollTo(0, 0)
  shownPage = document.body.dataset.page = at
  try { await pages[at](); lost(false) } catch (x) { if (me) x.lost ? lost(true) : show(say(x.message)) }
  // Whoever listens to the page or uses the keyboard starts at the top of the new one.
  if (turned && !page.contains(document.activeElement)) { const h = page.querySelector("h1"); h?.setAttribute("tabindex", "-1"); h?.focus({ preventScroll: true }) }
  clearInterval(timer)
  if (["live", "mine", "answers", "connect"].includes(at)) timer = setInterval(() => { if (!document.hidden && !document.querySelector("dialog")) again(at) }, 3000)
}
addEventListener("keydown", (e) => { if (e.key === "Escape" && picked && shownPage === "live" && !document.querySelector("dialog")) pick() })
// Back from another tab: at once, not after the next three seconds.
document.addEventListener("visibilitychange", () => { if (me && !document.hidden && ["live", "mine", "answers", "connect"].includes(shownPage) && !document.querySelector("dialog")) again(shownPage) })
document.querySelector("#logout").addEventListener("click", async () => { await api("/v1/logout", "POST").catch(() => {}); me = null; route() })
addEventListener("hashchange", route)
api("/v1/me").then((p) => { me = p }).catch(() => {}).finally(route)
