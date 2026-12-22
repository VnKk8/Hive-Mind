// The dashboard. It shows who is there and how many, never what somebody wrote.
const page = document.querySelector("#page"), bar = document.querySelector("header")
let me = null, timer = 0, known = new Set()

/** el("p", {class: "soft"}, "text", child). Text is always text, never HTML. */
function el(tag, attributes = {}, ...children) {
  const svg = ["svg", "g", "path", "circle", "ellipse", "text", "line"].includes(tag)
  const node = svg ? document.createElementNS("http://www.w3.org/2000/svg", tag) : document.createElement(tag)
  for (const [k, v] of Object.entries(attributes)) {
    if (k.startsWith("on")) node.addEventListener(k.slice(2), v)
    else if (typeof v === "boolean") node.toggleAttribute(k, v)
    else if (v != null) node.setAttribute(k, v)
  }
  node.append(...shown(children))
  return node
}
const shown = (children) => children.flat().filter((c) => c != null && c !== false)
const show = (...children) => page.replaceChildren(...shown(children))
const brush = () => el("svg", { class: "brush", viewBox: "0 0 220 14", "aria-hidden": "true" }, el("path", { d: "M2 9C30 3 66 2 104 3.500 146 5 178 3 214 6l3 1.500-9 .500c-40 2-70 .500-106 1.500C70 10.500 40 12.500 8 12.500Z" }))
const title = (text, more) => [el("h1", {}, text), brush(), more && el("p", { class: "soft" }, more)]

async function api(path, method = "GET", body) {
  const r = await fetch(path, { method, headers: { "x-hive": "dashboard", ...(body === undefined ? {} : { "content-type": "application/json" }) }, body: body === undefined ? undefined : JSON.stringify(body) })
  const answer = r.status === 204 ? {} : await r.json().catch(() => ({}))
  if (r.status === 401 && path !== "/v1/login") { me = null; route() }
  if (!r.ok) throw new Error(answer.error ?? `The server answered with ${r.status}.`)
  return answer
}
const say = (text, good) => el("p", { class: `say ${good ? "good" : "bad"}`, role: "status" }, text)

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

const words = { joined: "joined", "check failed": "has a failing check", question: "asked everybody a question", hint: "got a possible link", "room opened": "met in a room", "room grew": "more people in the room", message: "said something", solved: "settled a problem", "room closed": "the room closed" }
const clock = (s) => new Date(s * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })

/** Teams as soft shapes on a ring, open rooms between them. */
function map(data) {
  const W = 900, H = 600, n = data.teams.length, rooms = data.rooms.filter((r) => r.open).slice(0, 12)
  const svg = el("svg", { class: "map", viewBox: `0 0 ${W} ${H}`, role: "img", "aria-label": `${n} teams online, ${rooms.length} open rooms` })
  const place = {}
  data.teams.forEach((t, i) => { const a = (i / n) * 2 * Math.PI - Math.PI / 2; place[t.name] = n === 1 ? [W / 2, H * .3] : [W / 2 + 350 * Math.cos(a), H / 2 - 14 + 220 * Math.sin(a)] })
  // Every room starts between its teams. Then they push each other apart until none covers another.
  const spots = rooms.map((r, i) => {
    const seats = Object.keys(r.teams).map((t) => place[t]).filter(Boolean), mean = (k) => seats.reduce((a, p) => a + p[k], 0) / (seats.length || 1)
    return { r, seats, x: mean(0) * .5 + W / 4 + Math.cos(i * 2.4), y: mean(1) * .5 + H / 4 + Math.sin(i * 2.4) }
  }).filter((s) => s.seats.length)
  for (let step = 0; step < 60; step++) for (const a of spots) for (const b of spots) {
    const dx = b.x - a.x, dy = b.y - a.y, d = Math.hypot(dx, dy) || 1
    if (a !== b && d < 70) { const f = (70 - d) / d / 4; a.x -= dx * f; a.y -= dy * f; b.x += dx * f; b.y += dy * f }
  }
  const age = (r) => ({ class: known.has(r.id) ? "" : "new" })
  for (const { r, seats, x, y } of spots) svg.append(el("g", age(r), seats.map(([a, b]) => el("path", { class: "link", d: `M${x} ${y}Q${(x + a) / 2 + (b - y) * .12} ${(y + b) / 2 - (a - x) * .12} ${a} ${b}` }))))
  for (const { r, x, y } of spots) svg.append(el("g", age(r), el("circle", { cx: x, cy: y, r: 24, fill: "var(--deep)" }), el("path", { class: "room", d: `M${x - 23} ${y + 4}c1-17 13-27 26-26 14 1 23 12 21 26-2 13-13 21-25 20-11-1-20-8-22-18` }), el("text", { x, y: y + 6 }, String(Object.values(r.teams).reduce((a, b) => a + b, 0)))))
  known = new Set(spots.map((s) => s.r.id))
  data.teams.forEach((t, i) => {
    const [x, y] = place[t.name], size = Math.min(56, 36 + 4 * t.sessions), tint = `var(--t${i % 6})`
    svg.append(el("g", {}, el("ellipse", { cx: x, cy: y, rx: size * 1.5, ry: size, fill: "var(--dusk)" }), el("ellipse", { cx: x, cy: y, rx: size * 1.5, ry: size, fill: tint, opacity: .22 }), el("ellipse", { cx: x + 2, cy: y + 1, rx: size * 1.32, ry: size * .84, fill: tint, opacity: .24 }),
      el("text", { x, y: y + 6 }, t.name.length > 14 ? t.name.slice(0, 13) + "…" : t.name), el("text", { x, y: y + size + 20, class: "small" }, t.working ? `${t.sessions} online, ${t.working} working` : `${t.sessions} online`)))
  })
  return svg
}

async function live() {
  const data = await api("/v1/overview"), s = data.search, open = data.rooms.filter((r) => r.open).length
  const facts = [["Agents online", data.teams.reduce((a, t) => a + t.sessions, 0)], ["Open rooms", open], ["Open problems", data.teams.reduce((a, t) => a + t.open, 0)], ["Answers Hive remembers", data.remembered], ["Questions to the search model", s.calls.toLocaleString()], ["Tokens used for searching", s.tokens.toLocaleString()], ...(s.usual_ms ? [["Usual time per question", `${(s.usual_ms / 1000).toFixed(1)} s`]] : [])]
  if (location.hash && location.hash !== "#live") return
  show(...title("Who is working right now"),
    !s.set && say(me.admin ? "No search model is set, so nobody can be brought together yet. Set one under Search model." : "No search model is set yet, so nobody can be brought together. Your admin can set one."),
    s.problem && say(`The search model has a problem: ${s.problem.text}`),
    el("div", { class: "live" }, data.teams.length ? map(data) : el("p", {}, "Nobody is connected yet. ", el("a", { href: "#connect" }, "Connect your first agent"), "."),
      el("div", {}, el("ul", { class: "facts" }, facts.map(([k, v]) => el("li", {}, k, el("b", {}, String(v))))),
        el("h2", {}, "What just happened"), data.events.length ? el("ul", { class: "log" }, data.events.slice(0, 14).map((e) => el("li", {}, el("time", {}, clock(e.at)), `${e.teams.join(", ")}: ${words[e.what] ?? e.what}`))) : el("p", { class: "soft" }, "Nothing yet."))))
}

// ---- connect

function connect() {
  const url = location.origin
  show(...title("Connect your agent", "You need your personal token. Everything else works on its own from then on."),
    el("h2", {}, "OpenCode"), el("p", {}, "1. Save ", el("a", { href: "/clients/opencode.js", download: "index.js" }, "the plugin"), " as ", el("code", {}, "~/.config/opencode/hive/index.js"), "."),
    el("p", {}, "2. Add this to ", el("code", {}, "~/.config/opencode/opencode.json"), ":"), el("pre", {}, `{\n  "plugins": [\n    {\n      "package": "./hive",\n      "options": { "url": "${url}", "token": "{env:HIVE_TOKEN}" }\n    }\n  ]\n}`),
    el("p", {}, "3. Store your token in the environment variable HIVE_TOKEN and start OpenCode again."),
    el("h2", {}, "Claude Code"), el("pre", {}, `claude mcp add --transport http --scope user hive ${url}/mcp --header "Authorization: Bearer $HIVE_TOKEN"`),
    el("h2", {}, "Codex"), el("p", {}, "Add this to ", el("code", {}, "~/.codex/config.toml"), ":"), el("pre", {}, `[mcp_servers.hive]\nurl = "${url}/mcp"\nbearer_token_env_var = "HIVE_TOKEN"`),
    el("p", { class: "soft" }, "Claude Code and Codex use the same tools through MCP. There the agent reports its failed checks and looks for messages itself. OpenCode does both on its own."))
}

// ---- people

async function people(note) {
  const d = await api("/v1/admin/people"), names = d.teams.map((t) => t.name)
  const act = async (f, ok) => { try { const r = await f(); await people(ok?.(r)) } catch (x) { await people(say(x.message)) } }
  const handOver = (name) => (r) => el("div", { class: "say good" }, el("p", {}, `This is the token of ${name}. It is shown only now, so pass it on right away.`), el("div", { class: "token" }, el("code", {}, r.token), el("button", { class: "quiet", onclick: (e) => { navigator.clipboard?.writeText(r.token); e.target.textContent = "Copied" } }, "Copy")))
  const who = el("input", { required: true, maxlength: 60 }), team = el("select", {}, names.map((n) => el("option", {}, n))), admin = el("input", { type: "checkbox" }), fresh = el("input", { required: true, maxlength: 60 })
  const at = (name) => `/v1/admin/people/${encodeURIComponent(name)}`
  show(...title("People and teams", "Everybody signs in with a personal token. It tells Hive who somebody is and which team they belong to."), note ?? "",
    el("h2", {}, "People"), el("div", { class: "scroll" }, el("table", {}, el("thead", {}, el("tr", {}, ["Name", "Team", "Admin", ""].map((h) => el("th", {}, h)))), el("tbody", {}, d.people.map((p) => el("tr", {}, el("td", {}, p.name),
      el("td", {}, el("select", { "aria-label": `Team of ${p.name}`, onchange: (e) => act(() => api(at(p.name), "PATCH", { team: e.target.value })) }, names.map((n) => el("option", { selected: n === p.team }, n)))),
      el("td", {}, el("input", { type: "checkbox", "aria-label": `${p.name} is an admin`, checked: p.admin, onchange: (e) => act(() => api(at(p.name), "PATCH", { admin: e.target.checked })) })),
      el("td", {}, el("button", { class: "quiet", onclick: async () => { if (await confirmed(`The old token of ${p.name} stops working at once.`, "Make a new token")) act(() => api(at(p.name) + "/token", "POST"), handOver(p.name)) } }, "New token"), " ", el("button", { class: "quiet danger", onclick: async () => { if (await confirmed(`${p.name} can no longer use Hive.`, "Remove")) act(() => api(at(p.name), "DELETE")) } }, "Remove"))))))),
    el("h2", {}, "Add somebody"), el("form", { class: "row", onsubmit: (e) => { e.preventDefault(); act(() => api("/v1/admin/people", "POST", { name: who.value, team: team.value, admin: admin.checked }), handOver(who.value)) } }, el("label", {}, "Name", who), el("label", {}, "Team", team), el("label", { class: "check" }, admin, "Admin"), el("button", {}, "Add")),
    el("h2", {}, "Teams"), el("p", { class: "soft" }, "Teams meet each other unless you separate them. Both sides must allow it."),
    el("div", { class: "scroll" }, el("table", {}, el("thead", {}, el("tr", {}, ["Team", "May meet", ""].map((h) => el("th", {}, h)))), el("tbody", {}, d.teams.map((t) => {
      const save = (meets) => act(() => api(`/v1/admin/teams/${encodeURIComponent(t.name)}`, "PATCH", { meets })), others = names.filter((n) => n !== t.name)
      return el("tr", {}, el("td", {}, t.name), el("td", {}, el("label", { class: "check" }, el("input", { type: "checkbox", checked: !t.meets, onchange: (e) => save(e.target.checked ? null : others) }), "everybody"), t.meets && others.map((n) => el("label", { class: "check" }, el("input", { type: "checkbox", checked: t.meets.includes(n), onchange: (e) => save(e.target.checked ? [...t.meets, n] : t.meets.filter((m) => m !== n)) }), n))),
        el("td", {}, el("button", { class: "quiet danger", onclick: async () => { if (await confirmed(`The team ${t.name} will be removed.`, "Remove")) act(() => api(`/v1/admin/teams/${encodeURIComponent(t.name)}`, "DELETE")) } }, "Remove")))
    })))),
    el("form", { class: "row", onsubmit: (e) => { e.preventDefault(); act(() => api("/v1/admin/teams", "POST", { name: fresh.value })) } }, el("label", {}, "New team", fresh), el("button", {}, "Add team")))
}

// ---- search model

async function model(note) {
  const d = await api("/v1/admin/llm")
  const url = el("input", { type: "url", required: true, value: d.url ?? "", placeholder: "https://models.example.com/v1", disabled: d.fixed }), name = el("input", { required: true, value: d.model ?? "", disabled: d.fixed }), key = el("input", { type: "password", autocomplete: "off", disabled: d.fixed, placeholder: d.has_key ? "Stored. Leave empty to keep it." : "" })
  const input = () => ({ url: url.value, model: name.value, api_key: key.value, keep_key: d.has_key && !key.value }), out = el("div", {}, note ?? "")
  const test = el("button", { type: "button", class: "quiet", onclick: async () => {
    test.disabled = true; out.replaceChildren(el("p", { class: "say", role: "status" }, "Asking the model a small example question…"))
    try { const r = await api("/v1/admin/llm/test", "POST", d.fixed ? null : input()); out.replaceChildren(say(`${r.text} (${(r.ms / 1000).toFixed(1)} s)`, r.ok)) } catch (x) { out.replaceChildren(say(x.message)) }
    test.disabled = false
  } }, "Test")
  show(...title("Search model", "Hive uses this model for one thing only: to find out who can help whom. Any service with a chat completions address works, on your own server or from a provider. The agents keep their own models."),
    d.fixed && el("p", { class: "say" }, "The model is set in the configuration of the server, so it cannot be changed here."),
    el("form", { class: "tall", onsubmit: async (e) => { e.preventDefault(); try { await api("/v1/admin/llm", "PUT", input()); await model(say("Saved.", true)) } catch (x) { out.replaceChildren(say(x.message)) } } }, el("label", {}, "Address", url), el("label", {}, "Model name", name), el("label", {}, "API key", key), el("div", {}, !d.fixed && el("button", {}, "Save"), " ", test)), out)
}

// ---- which page

const pages = { live, connect, people, model }
async function route() {
  clearInterval(timer)
  bar.hidden = !me
  if (!me) return door()
  document.querySelector("#who").textContent = `${me.name}, ${me.team}`
  for (const a of document.querySelectorAll("[data-admin]")) a.hidden = !me.admin
  const at = pages[location.hash.slice(1)] && (me.admin || !["#people", "#model"].includes(location.hash)) ? location.hash.slice(1) : "live"
  for (const a of document.querySelectorAll("nav a")) a.hash === `#${at}` ? a.setAttribute("aria-current", "page") : a.removeAttribute("aria-current")
  try { await pages[at]() } catch (x) { if (me) show(say(x.message)) }
  if (at === "live") timer = setInterval(() => { if (!document.hidden) live().catch(() => {}) }, 3000)
}
document.querySelector("#logout").addEventListener("click", async () => { await api("/v1/logout", "POST").catch(() => {}); me = null; route() })
addEventListener("hashchange", route)
api("/v1/me").then((p) => { me = p }).catch(() => {}).finally(route)
