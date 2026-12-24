//! Hive with a knowledge base, a small web server in its place.
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures::future::BoxFuture;
use hive_server::{
    api::{App, router},
    config::Knowledge,
    engine::Hive,
    knowledge::{Client, Fault, NewEntry, Proof},
    llm::{self, Look, Problem},
    people::People,
    search::{Asker, Card, Hit, Hits, Kind, Search, Trouble, Turn, Verdict},
    swarm::Kept,
};
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Keeps what it is told and finds every entry that shares a longer word with the question.
#[derive(Default)]
struct Base {
    entries: Vec<Value>,
    asked: Vec<(String, Value)>,
    saved: Vec<(String, Value)>,
    proofs: Vec<(u64, Value)>,
    /// Answers with this status instead, a save only with the second one.
    fails: Option<u16>,
    refuses: Option<(u16, &'static str)>,
    no_team_b: bool,
    hangs: bool,
    /// Every save with this word gets this status.
    breaks: Option<(&'static str, u16)>,
    /// How many searches are running, and how many at most were.
    busy: (usize, usize),
    slow: bool,
}
type Shared = Arc<Mutex<Base>>;

fn refused(status: u16, why: &str) -> Response {
    (StatusCode::from_u16(status).unwrap(), Json(json!({ "error": why }))).into_response()
}

/// The team that is asking, or the refusal.
async fn enter(base: &Shared, h: &HeaderMap) -> Result<String, Response> {
    let (fails, hangs) = {
        let b = base.lock().unwrap();
        (b.fails, b.hangs)
    };
    if hangs {
        tokio::time::sleep(Duration::from_secs(60)).await
    }
    if let Some(s) = fails {
        return Err(refused(s, "it fails"));
    }
    if h.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer key-1") {
        return Err(refused(401, "this key is unknown"));
    }
    let team = h.get("x-team").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    if ["a", "b", "c", "payments"].contains(&team.as_str()) { Ok(team) } else { Err(refused(403, "this key does not speak for this team")) }
}

fn may_read(e: &Value, team: &str) -> bool {
    e["visible_to"].as_array().is_none_or(|v| e["team"] == team || v.iter().any(|t| t == team))
}

async fn search(State(base): State<Shared>, h: HeaderMap, Json(b): Json<Value>) -> Response {
    let team = match enter(&base, &h).await {
        Ok(t) => t,
        Err(r) => return r,
    };
    let slow = {
        let mut b = base.lock().unwrap();
        b.busy = (b.busy.0 + 1, b.busy.1.max(b.busy.0 + 1));
        b.slow
    };
    if slow {
        tokio::time::sleep(Duration::from_millis(50)).await
    }
    let mut base = base.lock().unwrap();
    base.busy.0 -= 1;
    base.asked.push((team.clone(), b.clone()));
    let question = b["question"].as_str().unwrap().to_lowercase();
    let words: Vec<&str> = question.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 4).collect();
    let found: Vec<_> =
        base.entries.iter().filter(|e| may_read(e, &team) && words.iter().any(|w| e["text"].as_str().unwrap().to_lowercase().contains(w))).cloned().collect();
    Json(json!({ "by_meaning": true, "entries": found })).into_response()
}

async fn save(State(base): State<Shared>, h: HeaderMap, Json(b): Json<Value>) -> Response {
    let team = match enter(&base, &h).await {
        Ok(t) => t,
        Err(r) => return r,
    };
    let mut base = base.lock().unwrap();
    base.saved.push((team.clone(), b.clone()));
    if let Some((s, why)) = base.refuses {
        return refused(s, why);
    }
    if let Some((word, status)) = base.breaks
        && b["text"].as_str().unwrap().contains(word)
    {
        return refused(status, "a fault in the service");
    }
    if base.no_team_b && b["visible_to"].as_array().is_some_and(|v| v.contains(&json!("b"))) {
        return refused(422, "there is no team b");
    }
    let id = base.entries.len() as u64 + 1;
    base.entries.push(entry(id, &team, b["text"].as_str().unwrap(), json!({ "visible_to": b["visible_to"] })));
    (StatusCode::CREATED, Json(json!({ "id": id, "known": false, "wording": format!("w{id}"), "state": "valid", "trust": "stated" }))).into_response()
}

async fn prove(State(base): State<Shared>, h: HeaderMap, Path(id): Path<u64>, Json(b): Json<Value>) -> Response {
    if let Err(r) = enter(&base, &h).await {
        return r;
    }
    let mut base = base.lock().unwrap();
    if !base.entries.iter().any(|e| e["id"] == id && e["wording"] == b["wording"]) {
        return refused(409, "somebody changed this entry meanwhile, read it again");
    }
    base.proofs.push((id, b));
    Json(json!({ "state": "valid", "trust": "stated" })).into_response()
}

async fn read(State(base): State<Shared>, h: HeaderMap, Path(id): Path<u64>) -> Response {
    if let Err(r) = enter(&base, &h).await {
        return r;
    }
    base.lock().unwrap().entries.iter().find(|e| e["id"] == id).map_or(refused(404, "there is no such entry"), |e| Json(e.clone()).into_response())
}

fn entry(id: u64, team: &str, text: &str, more: Value) -> Value {
    let mut e = json!({ "id": id, "kind": "solved", "text": text, "about": "failure:x", "team": team, "trust": "stated", "state": "valid", "wording": format!("w{id}"),
        "check_again": false, "confirmed_at": "2026-12-20T09:00:00+00:00", "objection": null, "visible_to": null });
    for (k, v) in more.as_object().unwrap() {
        e[k] = v.clone()
    }
    e
}

async fn base() -> (SocketAddr, Shared) {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let shared = Shared::default();
    let app = Router::new()
        .route("/health", get(|| async { Json(json!({ "database": true, "embeddings": true })) }))
        .route("/v1/search", post(search))
        .route(
            "/v1/entries",
            post(save).get(|State(b): State<Shared>, h: HeaderMap| async move { enter(&b, &h).await.map(|_| Json(json!({ "entries": [] }))) }),
        )
        .route("/v1/entries/{id}", get(read))
        .route("/v1/entries/{id}/proofs", post(prove))
        .with_state(shared.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (at, shared)
}

fn settings(at: SocketAddr) -> Knowledge {
    Knowledge { url: format!("http://{at}/"), api_key: "key-1".into(), teams: [("Team P".to_string(), "payments".to_string())].into() }
}

fn new_entry() -> NewEntry {
    NewEntry {
        about: "failure:shop/total".into(),
        text: "Failed check: total. Settled: the limit is 500.".into(),
        proof: Proof { link: "hive:r1-5".into(), quote: None },
        visible_to: None,
        overrides: vec![],
    }
}

// ---- the connection

#[tokio::test]
async fn it_asks_and_saves_in_the_name_of_the_team() {
    let (at, b) = base().await;
    b.lock().unwrap().entries = vec![
        entry(7, "b", "the limit [is] 500", json!({ "state": "doubtful", "objection": { "quote": "it is 600" }, "visible_to": ["a"] })),
        entry(8, "b", "who knows the limit?", json!({ "kind": "question" })),
        entry(9, "b", "the limit of old", json!({ "visible_to": "nobody knows", "objection": { "link": "entry:7", "quote": null } })),
    ];
    let c = Client::new(Some(settings(at)));
    let found = c.search("A", "limit: expected 500").await.unwrap();
    assert_eq!(found.len(), 2, "an open question is no answer");
    assert_eq!(found[1].limited.as_deref(), Some(&[][..]), "if it does not say who may read it, only those who found it");
    assert_eq!(found[1].objection.as_deref(), Some("a newer entry says something else"));
    let e = &found[0];
    assert_eq!((e.id, e.team.as_str(), e.text.as_str(), e.wording.as_str()), (7, "b", "the limit (is) 500", "w7"));
    assert_eq!(
        (e.doubtful, e.objection.as_deref(), e.confirmed.as_str(), e.limited.as_deref()),
        (true, Some("somebody objects: it is 600"), "2026-12-20", Some(&["a".to_string()][..]))
    );
    let saved = c.save("Team P", &new_entry()).await.unwrap();
    assert_eq!(saved.1, format!("w{}", saved.0));
    let b = b.lock().unwrap();
    assert_eq!((b.asked[0].0.as_str(), b.saved[0].0.as_str()), ("a", "payments"));
    assert_eq!(
        b.saved[0].1,
        json!({ "kind": "solved", "about": "failure:shop/total", "text": "Failed check: total. Settled: the limit is 500.", "proof": { "proof": "person", "link": "hive:r1-5" } })
    );
}

#[tokio::test]
async fn a_redirect_does_not_carry_the_key_away() {
    let (at, other) = base().await;
    let app = Router::new().route("/v1/search", post(move || async move { axum::response::Redirect::temporary(&format!("http://{at}/v1/search")) }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let from = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    assert!(matches!(Client::new(Some(settings(from))).search("A", "x").await, Err(Fault::Denied(_))));
    assert!(other.lock().unwrap().asked.is_empty());
}

#[tokio::test]
async fn an_empty_answer_to_a_proof_is_fine() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let app = Router::new().route("/v1/entries/7/proofs", post(|| async { StatusCode::NO_CONTENT })).route("/v1/entries", get(|| async { "[]" }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let c = Client::new(Some(settings(l.local_addr().unwrap())));
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    c.prove("A", 7, "w7", &Proof { link: "hive:r1-5".into(), quote: None }, true).await.unwrap();
    c.try_team("A").await.unwrap();
}

#[tokio::test]
async fn a_failure_says_what_helps() {
    let (at, b) = base().await;
    let c = Client::new(Some(settings(at)));
    let fault = |r: Result<Vec<hive_server::knowledge::Entry>, Fault>| r.unwrap_err();
    assert!(matches!(fault(c.search("Team Z", "x").await), Fault::Denied(t) if t.contains("Team Z") && t.contains("team-z")));
    assert!(matches!(fault(c.search("Ж", "x").await), Fault::Denied(t) if t.contains("Ж")));
    b.lock().unwrap().refuses = Some((422, "the text is too short"));
    assert_eq!(c.save("A", &new_entry()).await.unwrap_err(), Fault::Refused(422, "the text is too short".into()));
    let wrong = |url: String, key: &str| Client::new(Some(Knowledge { url, api_key: key.into(), teams: Default::default() }));
    assert!(matches!(fault(wrong(format!("http://{at}"), "other").search("A", "x").await), Fault::Denied(_)));
    assert!(matches!(fault(wrong(format!("http://{at}/elsewhere"), "key-1").search("A", "x").await), Fault::Denied(_)));
    assert!(matches!(fault(wrong("http://127.0.0.1:1".into(), "key-1").search("A", "x").await), Fault::Away(_)));
    assert!(matches!(fault(Client::new(None).search("A", "x").await), Fault::Away(_)));
}

#[tokio::test]
async fn after_a_failure_it_is_left_alone_for_a_while() {
    let (at, b) = base().await;
    let c = Client::new(Some(settings(at)));
    b.lock().unwrap().fails = Some(503);
    assert!(matches!(c.search("A", "x").await, Err(Fault::Away(_))));
    assert!(c.usage.lock().unwrap().problem().unwrap().1.contains("it fails"));
    b.lock().unwrap().fails = None;
    assert!(matches!(c.search("A", "x").await, Err(Fault::Away(_))), "it rests");
    assert!(b.lock().unwrap().asked.is_empty());
    c.set(c.settings());
    assert!(c.search("A", "x").await.is_ok(), "new settings are tried at once");
    assert!(c.usage.lock().unwrap().problem().is_none());
}

#[tokio::test]
async fn one_that_hangs_costs_five_seconds_once() {
    let (at, b) = base().await;
    b.lock().unwrap().hangs = true;
    let c = Client::new(Some(settings(at)));
    let started = Instant::now();
    assert!(matches!(c.search("A", "x").await, Err(Fault::Away(_))));
    assert!(started.elapsed() < Duration::from_secs(6));
    let started = Instant::now();
    assert!(c.search("A", "x").await.is_err());
    assert!(started.elapsed() < Duration::from_millis(100));
}

// ---- asking it

/// A line with "rule" explains every problem that shares its first word, one with "maybe" could. Problems with the same words after "same:" are one.
#[derive(Default)]
struct Script {
    broken: bool,
    /// A known answer with this word says the same as every new one, or cannot be true together with it.
    same: Option<&'static str>,
    against: Option<&'static str>,
}

impl Search for Script {
    fn compare<'a>(&'a self, _: &'a str, known: &'a [String]) -> BoxFuture<'a, Result<Verdict, Problem>> {
        let at = |word: Option<&str>| known.iter().position(|k| word.is_some_and(|w| k.contains(w)));
        let against: Vec<usize> = (0..known.len()).filter(|i| self.against.is_some_and(|w| known[*i].contains(w))).collect();
        let verdict = at(self.same).map(Verdict::Same).unwrap_or(if against.is_empty() { Verdict::New } else { Verdict::Contradicts(against) });
        Box::pin(async move { if self.broken { Err(Problem::Missing) } else { Ok(verdict) } })
    }

    fn same_work<'a>(&'a self, _: &'a Card, others: &'a [Card]) -> BoxFuture<'a, Result<Vec<String>, Problem>> {
        Box::pin(async { Ok(others.iter().filter(|c| c.working_on.contains("together")).map(|c| c.id.clone()).collect()) })
    }

    fn fits<'a>(&'a self, askers: &'a [Asker], cards: &'a [Card], _: Look, _: Turn) -> BoxFuture<'a, Result<Hits, Problem>> {
        Box::pin(async move {
            if self.broken {
                return Err(Problem::Failed("down".into()));
            }
            let mut hits = Hits::new();
            for (a, t) in askers.iter().flat_map(|a| a.troubles.iter().map(move |t| (a, t))) {
                let word = t.text.split(' ').next().unwrap();
                let list = hits.entry((a.id.clone(), t.key.clone())).or_default();
                for c in cards {
                    let lines = c.learned.iter().filter(|l| l.contains(word) && (l.contains("rule") || l.contains("maybe")));
                    list.extend(lines.map(|l| Hit { card: c.id.clone(), kind: Kind::Knows, text: l.clone(), sure: l.contains("rule") }));
                    let same = c.stuck.iter().filter(|o| o.text.split_once("same:").is_some_and(|o| t.text.split_once("same:").is_some_and(|t| t.1 == o.1)));
                    list.extend(same.map(|o| Hit { card: c.id.clone(), kind: Kind::Stuck(o.key.clone()), text: o.text.clone(), sure: true }));
                }
            }
            Ok(hits)
        })
    }
}

struct Lab {
    hive: Arc<Hive>,
    base: Shared,
    tokens: Vec<String>,
    dir: tempfile::TempDir,
}

async fn lab(script: Script) -> Lab {
    let dir = tempfile::tempdir().unwrap();
    let (mut people, mut tokens) = (People::open(dir.path()).unwrap(), vec![]);
    for t in ["A", "B", "C"] {
        people.add_team(t).unwrap();
        tokens.push(people.add_person(&format!("p{t}"), t, t == "A").unwrap());
    }
    let hive = Hive::new(people, Arc::new(script), Duration::from_secs(3600), Duration::from_secs(3));
    let (at, base) = base().await;
    hive.knowledge.set(Some(settings(at)));
    Lab { hive, base, tokens, dir }
}

impl Lab {
    fn join(&self, team: &str, learned: &[&str]) -> String {
        let id = self.hive.with(|s| s.open(&format!("p{team}"), &format!("client-{team}"), &format!("project-{team}"), "test", Instant::now())).unwrap();
        self.tool(&id, "hive_profile", json!({ "working_on": "tests", "learned": learned }));
        id
    }
    fn tool(&self, id: &str, tool: &str, input: Value) -> String {
        self.hive.tool(id, tool, &input)
    }
    async fn fail(&self, id: &str, name: &str, text: &str) {
        self.hive.failed(id, &[Trouble { key: name.into(), text: text.into() }]);
        for _ in 0..400 {
            tokio::time::sleep(Duration::from_millis(5)).await;
            if self.hive.with(|s| s.session(id).is_none_or(|x| x.searching == 0)) {
                return;
            }
        }
        panic!("still searching");
    }
    fn inbox(&self, id: &str) -> String {
        self.hive.with(|s| s.unread(id)).iter().map(|m| m.text.clone()).collect::<Vec<_>>().join("\n")
    }
    /// Fails, meets somebody who knows the rule, and settles it.
    async fn settle(&self, a: &str, check: &str, answer: &str) {
        self.fail(a, check, "expected 0, received 4.90").await;
        let room = self.hive.with(|s| s.mine("pA"))["agents"][0]["rooms"][0]["id"].as_str().unwrap().to_string();
        assert!(self.tool(a, "hive_solved", json!({ "room": room, "answer": answer })).starts_with("SENT"));
        self.kept().await
    }
    async fn kept(&self) {
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            self.hive.clone().keep().await
        }
    }
    fn saved(&self) -> Vec<(String, Value)> {
        self.base.lock().unwrap().saved.clone()
    }
    /// It rests after a failure. New settings end that.
    fn no_rest(&self) {
        self.hive.knowledge.set(self.hive.knowledge.settings())
    }
    fn knows(&self, entries: Vec<Value>) {
        self.base.lock().unwrap().entries = entries
    }
}

fn has(text: &str, parts: &[&str]) {
    for p in parts {
        assert!(text.contains(p), "missing: {p}\nin: {text}")
    }
}
fn has_not(text: &str, parts: &[&str]) {
    for p in parts {
        assert!(!text.contains(p), "must not be there: {p}\nin: {text}")
    }
}

#[tokio::test]
async fn what_is_known_there_reaches_the_agent() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(1, "b", "shipping rule: free from 60", json!({})), entry(2, "other-team", "shipping maybe slow", json!({ "check_again": true }))]);
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["maps"]));
    l.fail(&a, "shipping is free", "expected 0, received 4.90").await;
    has(&l.inbox(&a), &["Room r1", "- The knowledge base (entry 1, B team, last confirmed on 2026-12-20): \"shipping rule: free from 60\""]);
    has_not(&l.inbox(&a), &["slow", "Nobody found"]);
    assert_eq!(l.inbox(&b), "", "nobody is disturbed for something that is written down");
    let base = l.base.lock().unwrap();
    assert_eq!(base.asked.len(), 1);
    assert_eq!((base.asked[0].0.as_str(), base.asked[0].1["question"].as_str().unwrap()), ("a", "shipping is free: expected 0, received 4.90"));
    let seen = l.hive.with(|s| s.mine("pA"));
    let shown = &seen["agents"][0]["rooms"][0]["knows"][0];
    assert_eq!(shown["from"], "Knowledge base");
    for (part, is) in [
        ("kind", json!("base")),
        ("entry", json!(1)),
        ("team", json!("B")),
        ("confirmed", json!("2026-12-20")),
        ("alone", json!(false)),
        ("check_again", json!(false)),
        ("doubtful", json!(false)),
        ("limited", json!(false)),
    ] {
        assert_eq!(shown[part], is, "{part}");
    }
    assert_eq!(l.hive.with(|s| s.overview(None, "pA", std::time::Instant::now()))["results"]["kept"], 1);
}

#[tokio::test]
async fn an_agent_hears_whether_anybody_has_confirmed_an_entry() {
    let l = lab(Script::default()).await;
    let a = l.join("A", &["own"]);
    for (id, proofs, said) in [(1, json!(1), "written down on 2026-12-20, nobody has confirmed it since"), (2, json!(2), "last confirmed on 2026-12-20")] {
        l.knows(vec![entry(id, "b", &format!("shipping rule {id}: free from 60"), json!({ "proofs": proofs }))]);
        l.fail(&a, &format!("shipping is free {id}"), "expected 0, received 4.90").await;
        has(&l.inbox(&a), &[&format!("- The knowledge base (entry {id}, B team, {said}): \"shipping rule {id}: free from 60\"")]);
    }
}

#[tokio::test]
async fn a_possible_link_there_names_nobody_to_ask() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(2, "other-team", "shipping maybe slow", json!({ "check_again": true }))]);
    let a = l.join("A", &["own"]);
    l.fail(&a, "shipping is free", "x").await;
    has(
        &l.inbox(&a),
        &["Only possible links", "(entry 2, other-team, last confirmed on 2026-12-20, to be checked again)", "hive_ask", "hive_solved, room \"r1\""],
    );
    has_not(&l.inbox(&a), &["brings them in"]);
}

#[tokio::test]
async fn a_doubtful_entry_never_clearly_fits() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(1, "b", "shipping rule: free from 60", json!({ "state": "doubtful", "objection": { "quote": "it is 50 now" } }))]);
    let a = l.join("A", &["own"]);
    l.fail(&a, "shipping is free", "x").await;
    has(&l.inbox(&a), &["Only possible links", "doubtful, because somebody objects: it is 50 now", "free from 60"]);
}

#[tokio::test]
async fn an_entry_stays_with_the_teams_that_may_read_it() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(1, "b", "shipping rule: secret 60", json!({ "visible_to": ["a"] })), entry(2, "b", "shipping rule: open 60", json!({}))]);
    let (a, c) = (l.join("A", &["own"]), l.join("C", &["mine"]));
    l.fail(&a, "shipping one", "same: 7").await;
    l.fail(&c, "shipping two", "same: 7").await;
    has(&l.inbox(&a), &["secret 60", "open 60"]);
    has(&l.inbox(&c), &["room r1", "open 60"]);
    has_not(&l.inbox(&c), &["secret"]);
    has_not(&l.hive.with(|s| s.mine("pC")).to_string(), &["secret"]);
    has(&l.hive.with(|s| s.mine("pA")).to_string(), &["secret"]);
}

#[tokio::test]
async fn without_a_search_model_it_still_shows_what_is_known() {
    let l = lab(Script { broken: true, ..Script::default() }).await;
    l.knows((1..=5).map(|i| entry(i, "b", &format!("shipping rule {i}"), json!({}))).collect());
    let a = l.join("A", &["own"]);
    l.fail(&a, "shipping is free", "x").await;
    has(&l.inbox(&a), &["Only possible links", "shipping rule 1", "shipping rule 3", "The search does not work right now"]);
    has_not(&l.inbox(&a), &["shipping rule 4"]);
}

#[tokio::test]
async fn when_it_is_away_everything_goes_on_as_without_it() {
    let l = lab(Script::default()).await;
    l.base.lock().unwrap().fails = Some(503);
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.fail(&a, "shipping is free", "x").await;
    has(&l.inbox(&a), &["room r1 with an agent of the B team", "shipping rule of B"]);
    has_not(&l.inbox(&a), &["nowledge base"]);
}

// ---- keeping what was settled

#[tokio::test]
async fn a_settled_problem_is_saved_for_good() {
    let l = lab(Script::default()).await;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule: free from 60"]));
    l.settle(&a, "shipping is free", "The check is outdated.").await;
    let saved = l.saved();
    assert_eq!(saved.len(), 1, "once: {saved:?}");
    let (team, e) = &saved[0];
    assert_eq!((team.as_str(), e["kind"].as_str(), e["about"].as_str()), ("a", Some("solved"), Some("failure:project-A/shipping is free")));
    assert_eq!(
        e["text"],
        "Failed check in project-A: shipping is free: expected 0, received 4.90. Settled: The check is outdated. Colleagues said: B team: shipping rule: free from 60"
    );
    assert_eq!(e["proof"]["proof"], "person");
    has(e["proof"]["link"].as_str().unwrap(), &["hive:r1-"]);
    assert!(e.get("visible_to").is_none() && e.get("overrides").is_none());
    assert_eq!(l.hive.with(|s| s.answers(None))["answers"][0]["saved"], true);

    // The next one gets it once, as the knowledge base has it.
    let c = l.join("C", &["other"]);
    l.base.lock().unwrap().entries[0]["text"] = json!("shipping rule, corrected by a person");
    l.fail(&c, "shipping again", "x").await;
    has(&l.inbox(&c), &["corrected by a person"]);
    has_not(&l.inbox(&c), &["Hive remembers"]);
}

#[tokio::test]
async fn a_question_is_saved_too() {
    let l = lab(Script::default()).await;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["Which rule: free from 60"]));
    l.tool(&a, "hive_ask", json!({ "text": "Which limit is right?" }));
    l.kept().await;
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "60." }));
    l.kept().await;
    let e = &l.saved()[0].1;
    assert_eq!(e["about"], "question:project-A");
    has(e["text"].as_str().unwrap(), &["Question in project-A: Which limit is right? Settled: 60. Colleagues said: B team"]);
}

#[tokio::test]
async fn the_same_in_other_words_confirms_what_is_there() {
    let l = lab(Script { same: Some("known long"), ..Script::default() }).await;
    l.knows(vec![entry(7, "b", "shipping maybe, known long ago", json!({}))]);
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "The check is outdated.").await;
    assert!(l.saved().is_empty());
    let proofs = l.base.lock().unwrap().proofs.clone();
    assert_eq!(proofs.len(), 1);
    assert_eq!((proofs[0].0, proofs[0].1["result"].as_str(), proofs[0].1["wording"].as_str()), (7, Some("confirmed"), Some("w7")));
    assert_eq!(l.hive.with(|s| s.answers(None))["answers"][0]["saved"], true);
}

#[tokio::test]
async fn what_only_some_may_read_is_no_reason_to_save_nothing() {
    let l = lab(Script { same: Some("known long"), ..Script::default() }).await;
    l.knows(vec![entry(7, "b", "shipping, known long ago", json!({ "visible_to": ["a"] }))]);
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "The check is outdated.").await;
    assert_eq!((l.saved().len(), l.base.lock().unwrap().proofs.len()), (1, 0));
}

#[tokio::test]
async fn a_contradiction_is_saved_and_named() {
    let l = lab(Script { against: Some("from 50"), ..Script::default() }).await;
    l.knows(vec![entry(7, "b", "shipping, free from 50", json!({}))]);
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "Free from 60.").await;
    assert_eq!(l.saved()[0].1["overrides"], json!([7]));
}

#[tokio::test]
async fn every_entry_it_contradicts_is_named() {
    let l = lab(Script { against: Some("from 50"), ..Script::default() }).await;
    l.knows(vec![
        entry(7, "b", "shipping, free from 50", json!({})),
        entry(8, "b", "shipping is slow", json!({})),
        entry(9, "c", "shipping costs nothing from 50 on, so from 50", json!({})),
    ]);
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "Free from 60.").await;
    assert_eq!(l.saved()[0].1["overrides"], json!([7, 9]));
}

#[tokio::test]
async fn the_new_words_are_not_lost_if_they_were_not_the_same_after_all() {
    let l = lab(Script { same: Some("known long"), ..Script::default() }).await;
    l.knows(vec![entry(7, "b", "shipping maybe, known long ago", json!({}))]);
    // The entry was not shown to this agent, so it says the same on its own account.
    let there = l.hive.knowledge.settings();
    l.hive.knowledge.set(None);
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "The certificate has expired.").await;
    l.hive.knowledge.set(there);
    l.kept().await;
    let proof = l.base.lock().unwrap().proofs[0].1.clone();
    has(proof["proof"]["quote"].as_str().unwrap(), &["The certificate has expired."]);
    let c = l.join("C", &["other"]);
    l.fail(&c, "shipping again", "rule").await;
    has(&l.inbox(&c), &["Hive remembers", "The certificate has expired."]);
}

#[tokio::test]
async fn whoever_repeats_what_it_was_shown_confirms_nothing() {
    let l = lab(Script { same: Some("known long"), ..Script::default() }).await;
    l.knows(vec![entry(7, "b", "shipping rule, known long ago", json!({}))]);
    let a = l.join("A", &["own"]);
    l.settle(&a, "shipping is free", "It is the rule.").await;
    assert_eq!((l.saved().len(), l.base.lock().unwrap().proofs.len()), (0, 0));
    assert_eq!(l.hive.with(|s| (s.answers(None)["answers"][0]["saved"].clone(), s.waiting_to_be_kept())), (json!(true), 0));
    assert_eq!(l.hive.with(|s| s.answers(None))["answers"][0]["entry"], 7);
    let room = l.hive.with(|s| s.mine("pA"))["agents"][0]["rooms"][0].clone();
    assert_eq!(room["said"].as_array().unwrap().last().unwrap()["entry"], 7, "the room says so as well");
}

#[tokio::test]
async fn what_a_person_removed_there_is_not_told_from_memory() {
    let l = lab(Script::default()).await;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["price rule of B"]));
    l.settle(&a, "price is wrong", "The rule is 60.").await;
    let c = l.join("C", &["other"]);
    // It is there, but the search there does not find it.
    let kept = l.base.lock().unwrap().entries[0].clone();
    let hidden = |more: Value| {
        let mut e = kept.clone();
        e["text"] = json!("nothing like it");
        for (k, v) in more.as_object().unwrap() {
            e[k] = v.clone()
        }
        l.knows(vec![e]);
    };
    hidden(json!({}));
    l.fail(&c, "price one", "x").await;
    has(&l.inbox(&c), &["Hive remembers", "The rule is 60."]);
    l.hive.with(|s| s.close(&c, Instant::now()));
    // While it is away, Hive goes by what it knows.
    l.base.lock().unwrap().fails = Some(503);
    let c = l.join("C", &["other"]);
    l.fail(&c, "price two", "x").await;
    has(&l.inbox(&c), &["Hive remembers"]);
    l.hive.with(|s| s.close(&c, Instant::now()));
    l.base.lock().unwrap().fails = None;
    l.no_rest();
    // Somebody objects there.
    hidden(json!({ "state": "doubtful" }));
    let c = l.join("C", &["other"]);
    l.fail(&c, "price three", "x").await;
    has_not(&l.inbox(&c), &["This may explain it:\n- Hive remembers"]);
    l.hive.with(|s| s.close(&c, Instant::now()));
    assert_eq!(l.hive.with(|s| s.answers(None))["answers"].as_array().unwrap().len(), 1);
    // Removed.
    hidden(json!({ "removed_at": "2026-12-23T09:00:00+00:00" }));
    let c = l.join("C", &["other"]);
    l.fail(&c, "price four", "x").await;
    has_not(&l.inbox(&c), &["Hive remembers", "The rule is 60."]);
    assert_eq!(l.hive.with(|s| s.answers(None))["answers"], json!([]));
}

#[tokio::test]
async fn teams_that_are_separated_later_no_longer_read_each_other_there() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(1, "a", "shipping rule of A", json!({})), entry(2, "elsewhere", "shipping rule of others", json!({}))]);
    l.hive.people.write().unwrap().set_meets("A", Some(["B".to_string()].into())).unwrap();
    let (b, c) = (l.join("B", &["own"]), l.join("C", &["other"]));
    l.fail(&c, "shipping one", "x").await;
    l.fail(&b, "shipping two", "y").await;
    has(&l.inbox(&c), &["shipping rule of others"]);
    has_not(&l.inbox(&c), &["shipping rule of A"]);
    has(&l.inbox(&b), &["shipping rule of A"]);
}

#[tokio::test]
async fn an_entry_for_a_part_of_the_product_says_so() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(1, "b", "shipping rule: free", json!({ "applies_to": { "brand": "north", "country": ["bg", "ro"] } }))]);
    let a = l.join("A", &["own"]);
    l.fail(&a, "shipping is free", "x").await;
    has(&l.inbox(&a), &["Only for brand north, country bg or ro: shipping rule: free"]);
}

#[tokio::test]
async fn the_name_of_a_check_cannot_make_its_answer_unsavable() {
    let l = lab(Script::default()).await;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping total, error: timeout; call: refused", "The rule.").await;
    assert_eq!(l.saved()[0].1["about"], "failure:project-A/shipping total error: timeout call: refused");
}

#[tokio::test]
async fn one_answer_that_breaks_it_does_not_hold_up_the_others() {
    for (status, rests) in [(500, false), (503, true)] {
        let l = lab(Script::default()).await;
        l.base.lock().unwrap().breaks = Some(("First", status));
        let there = l.hive.knowledge.settings();
        l.hive.knowledge.set(None);
        let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
        l.settle(&a, "shipping one", "First.").await;
        l.settle(&a, "shipping two", "Second.").await;
        l.hive.knowledge.set(there);
        l.kept().await;
        assert_eq!(l.hive.knowledge.search("A", "anything").await.is_err(), rests, "a fault of one answer is no reason to stop asking");
        if rests {
            l.no_rest();
            l.kept().await;
        }
        let texts: Vec<String> = l.base.lock().unwrap().entries.iter().map(|e| e["text"].to_string()).collect();
        assert_eq!(texts.len(), 1, "{texts:?}");
        has(&texts[0], &["Second."]);
        assert_eq!(l.hive.with(|s| s.waiting_to_be_kept()), 1, "{status}: the first one waits, it is not given up");
        assert!(l.saved().len() < 6, "and it is not sent all the time: {}", l.saved().len());
        // The fault is gone.
        l.base.lock().unwrap().breaks = None;
        l.no_rest();
        assert!(l.hive.with(|s| s.to_keep(&|_, _| true, Instant::now() + Duration::from_secs(3600))).is_some());
    }
}

#[tokio::test]
async fn only_whoever_had_the_problem_settles_it_for_good() {
    let l = lab(Script::default()).await;
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.fail(&a, "shipping is free", "x").await;
    assert!(l.tool(&b, "hive_solved", json!({ "room": "r1", "answer": "Surely the clock." })).starts_with("SENT"));
    l.kept().await;
    assert!(l.saved().is_empty());
    l.inbox(&a);
    l.hive.with(|s| {
        let read: Vec<u64> = s.unread(&a).iter().map(|m| m.id).collect();
        s.progress(&a, 2, false, &read, Instant::now());
        s.progress(&b, 1, true, &[], Instant::now())
    });
    let (news, _) = l.hive.last_look(&a, Duration::from_secs(1)).await;
    assert!(news.iter().any(|m| m.text.contains("Not settled yet: room r1")), "{news:?}");
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The rule." }));
    l.kept().await;
    assert_eq!(l.saved().len(), 1);
}

#[tokio::test]
async fn an_answer_that_rests_on_a_limited_one_in_hive_is_limited_too() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(1, "b", "shipping rule: secret 60", json!({ "visible_to": ["a"] }))]);
    let a = l.join("A", &["own"]);
    l.settle(&a, "shipping one", "By the secret rule it is 60.").await;
    // A moment without the knowledge base: Hive's own memory answers.
    l.base.lock().unwrap().fails = Some(503);
    l.fail(&a, "shipping two", "x").await;
    has(&l.inbox(&a), &["Hive remembers from an earlier room (only for your team"]);
    l.tool(&a, "hive_solved", json!({ "room": "r2", "answer": "Again the secret 60." }));
    l.base.lock().unwrap().fails = None;
    l.no_rest();
    l.kept().await;
    assert_eq!(l.saved().iter().map(|s| s.1["visible_to"].clone()).collect::<Vec<_>>(), [json!([]), json!([])]);
    assert_eq!(l.hive.with(|s| s.answers(Some("C")))["answers"], json!([]));
}

#[tokio::test]
async fn two_rooms_that_become_one_do_not_forget_what_was_limited() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(1, "b", "zones maybe: secret 60", json!({ "visible_to": ["a"] }))]);
    let (c, a) = (l.join("C", &["fee maybe"]), l.join("A", &["own"]));
    l.join("B", &["fee maybe b", "taxes maybe b"]);
    l.fail(&c, "taxes maybe", "one").await;
    l.fail(&a, "zones of A", "two").await;
    has(&l.inbox(&a), &["secret 60", "entry 1, B team, only for your team"]);
    // Later the model sees that both are stuck on the same thing.
    let same = [Hit { card: a.clone(), kind: Kind::Stuck("p1".into()), text: "zones of A: two".into(), sure: true }];
    l.hive.with(|s| s.gather(&c, "p1", &same, Instant::now()));
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "It is the secret 60." }));
    l.kept().await;
    assert_eq!(l.saved()[0].1["visible_to"], json!([]));
    has(&l.inbox(&c), &["settled it", "only its own team may read"]);
    has_not(&l.inbox(&c), &["secret"]);
}

#[tokio::test]
async fn colleagues_of_the_same_team_hear_a_limited_answer() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(1, "b", "shipping rule: secret 60", json!({ "visible_to": ["a"] }))]);
    let a = l.join("A", &["own"]);
    let a2 = l.hive.with(|s| s.open("pA", "client-A2", "project-A", "test", Instant::now())).unwrap();
    l.tool(&a2, "hive_profile", json!({ "working_on": "tests", "learned": ["mine"] }));
    let c = l.join("C", &["other"]);
    for (id, name) in [(&a, "shipping one"), (&a2, "shipping two"), (&c, "shipping three")] {
        l.fail(id, name, "same: 7").await
    }
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "It is the secret 60." }));
    has(&l.inbox(&a2), &["settled it: It is the secret 60."]);
    has(&l.inbox(&c), &["settled it"]);
    has_not(&l.inbox(&c), &["secret"]);
    // Whoever comes later reads what was said.
    let c2 = l.hive.with(|s| s.open("pC", "client-C2", "project-C", "test", Instant::now())).unwrap();
    l.tool(&c2, "hive_profile", json!({ "working_on": "tests", "learned": ["another"] }));
    l.fail(&c2, "shipping four", "same: 7").await;
    has(&l.inbox(&c2), &["Said so far"]);
    has_not(&l.inbox(&c2), &["secret"]);
    has_not(&l.hive.with(|s| s.mine("pC")).to_string(), &["secret"]);
}

#[tokio::test]
async fn a_check_that_failed_while_it_was_away_gets_its_answer_later() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(1, "b", "shipping rule: free from 60", json!({}))]);
    let a = l.join("A", &["own"]);
    l.base.lock().unwrap().fails = Some(503);
    l.fail(&a, "other", "x").await;
    l.base.lock().unwrap().fails = None;
    l.fail(&a, "shipping is free", "x").await;
    has(&l.inbox(&a), &["Nobody found yet"]);
    l.hive.clone().catch_up().await;
    has_not(&l.inbox(&a), &["free from 60"]);
    l.no_rest();
    l.hive.clone().catch_up().await;
    has(&l.inbox(&a), &["free from 60"]);
    let asked = l.base.lock().unwrap().asked.len();
    l.hive.clone().catch_up().await;
    assert_eq!(l.base.lock().unwrap().asked.len(), asked, "once is enough");
}

#[tokio::test]
async fn another_knowledge_base_starts_from_nothing() {
    let l = lab(Script::default()).await;
    let first = l.hive.knowledge.settings();
    l.hive.connect_knowledge(first.clone());
    l.knows(vec![entry(1, "b", "zones maybe slow", json!({}))]);
    let (a, c) = (l.join("A", &["own"]), l.join("C", &["mine"]));
    l.fail(&c, "zones zero", "x").await;
    l.join("B", &["price rule of B"]);
    l.settle(&a, "price is wrong", "The rule is 60.").await;
    let (at, second) = base().await;
    second.lock().unwrap().entries = vec![entry(1, "b", "shipping rule: secret 60", json!({ "visible_to": ["a"] }))];
    second.lock().unwrap().refuses = Some((422, "not yet"));
    l.hive.connect_knowledge(Some(settings(at)));
    l.kept().await;
    assert_eq!(second.lock().unwrap().entries.len(), 1);
    // The same one again: what it refused gets another chance.
    second.lock().unwrap().refuses = None;
    l.hive.connect_knowledge(Some(settings(at)));
    l.kept().await;
    assert_eq!(second.lock().unwrap().entries.len(), 2, "it is saved there as well");
    l.hive.connect_knowledge(Some(settings(at)));
    l.kept().await;
    assert_eq!(second.lock().unwrap().entries.len(), 2, "but only once");
    // Number 1 of the first one was for everybody.
    l.fail(&a, "shipping one", "same: 7").await;
    l.fail(&c, "shipping two", "same: 7").await;
    has_not(&l.inbox(&c), &["secret"]);
}

#[tokio::test]
async fn what_only_some_may_read_is_not_contradicted_in_public() {
    let l = lab(Script { against: Some("from 50"), ..Script::default() }).await;
    l.knows(vec![entry(7, "b", "shipping, free from 50", json!({ "visible_to": ["a"] }))]);
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "Free from 60.").await;
    assert_eq!(l.saved()[0].1.get("overrides"), None);
}

/// 60, then 80, then 60 again. The 80 must not win because nobody objected to it.
#[tokio::test]
async fn an_answer_that_comes_back_objects_to_what_replaced_it() {
    for (first, confirms) in [("shipping, known long: from 60", true), ("shipping maybe, known long: from 60", false)] {
        let l = lab(Script { same: Some("known long"), against: Some("from 80"), ..Script::default() }).await;
        l.knows(vec![entry(7, "a", first, json!({ "state": "doubtful" })), entry(8, "a", "shipping, now from 80", json!({}))]);
        let a = l.join("A", &["own"]);
        if confirms {
            l.join("B", &["shipping rule of B"]);
        }
        l.settle(&a, "shipping is free", "It is 60 again.").await;
        let proofs = l.base.lock().unwrap().proofs.clone();
        let said: Vec<_> = proofs.iter().map(|(id, p)| (*id, p["result"].as_str().unwrap())).collect();
        assert_eq!(said, [(8, "contradicted"), (7, "confirmed")][..1 + usize::from(confirms)], "{first}");
        has(proofs[0].1["proof"]["quote"].as_str().unwrap(), &["It is 60 again."]);
        assert_eq!((l.saved().len(), l.hive.with(|s| s.waiting_to_be_kept())), (0, 0));
    }
}

#[tokio::test]
async fn repeating_an_entry_word_for_word_confirms_nothing_either() {
    let l = lab(Script::default()).await;
    let a = l.join("A", &["own"]);
    let text = "Failed check in project-A: shipping rule: expected 0, received 4.90. Settled: It is 60.";
    l.knows(vec![entry(7, "a", text, json!({}))]);
    l.fail(&a, "shipping rule", "expected 0, received 4.90").await;
    has(&l.inbox(&a), &["entry 7"]);
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "It is 60." }));
    l.kept().await;
    let proofs = l.base.lock().unwrap().proofs.len();
    assert_eq!((l.saved().len(), proofs, l.hive.with(|s| s.waiting_to_be_kept())), (0, 0, 0));
}

#[tokio::test]
async fn the_same_words_again_object_to_what_replaced_them() {
    let l = lab(Script { against: Some("from 80"), ..Script::default() }).await;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "It is 60.").await;
    let text = l.saved()[0].1["text"].as_str().unwrap().to_string();
    // Hive was started again, and in between somebody found 80.
    let there = l.hive.knowledge.settings();
    l.hive.with(|s| s.answers(None))["answers"]
        .as_array()
        .unwrap()
        .iter()
        .for_each(|x| assert!(l.hive.with(|s| s.remove_answer(x["id"].as_u64().unwrap(), None))));
    l.hive.with(|s| s.take_objections());
    l.hive.knowledge.set(there);
    l.knows(vec![entry(1, "a", &text, json!({ "state": "doubtful" })), entry(8, "a", "shipping, now from 80", json!({}))]);
    let again = l.join("A", &["own"]);
    l.fail(&again, "shipping is free", "expected 0, received 4.90").await;
    l.tool(&again, "hive_solved", json!({ "room": "r2", "answer": "It is 60." }));
    l.kept().await;
    let last = l.saved().pop().unwrap().1;
    assert_eq!((last["text"].as_str().unwrap(), &last["overrides"]), (text.as_str(), &json!([8])));
}

#[tokio::test]
async fn an_answer_for_the_own_team_does_not_contradict_what_everybody_reads() {
    let l = lab(Script { against: Some("from 50"), ..Script::default() }).await;
    l.knows(vec![entry(1, "b", "shipping rule: secret 60", json!({ "visible_to": ["a"] })), entry(9, "b", "shipping, free from 50", json!({}))]);
    let a = l.join("A", &["own"]);
    l.settle(&a, "shipping is free", "It is the secret 60.").await;
    let saved = &l.saved()[0].1;
    assert_eq!((&saved["visible_to"], saved.get("overrides")), (&json!([]), None));
}

#[tokio::test]
async fn a_limited_link_that_comes_later_limits_the_answer_too() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(1, "b", "shipping maybe: secret 60", json!({ "visible_to": ["a"] }))]);
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping maybe slow"]));
    l.base.lock().unwrap().fails = Some(503);
    l.fail(&a, "shipping is free", "x").await;
    has_not(&l.inbox(&a), &["secret"]);
    l.base.lock().unwrap().fails = None;
    l.no_rest();
    l.hive.clone().catch_up().await;
    has(&l.inbox(&a), &["Another possible link", "secret 60"]);
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "It is the secret 60." }));
    l.kept().await;
    assert_eq!(l.saved()[0].1["visible_to"], json!([]));
}

#[tokio::test]
async fn an_entry_that_not_every_reader_may_see_does_not_stand_for_the_answer() {
    let l = lab(Script { same: Some("known long"), ..Script::default() }).await;
    l.hive.people.write().unwrap().set_meets("A", Some(["B".to_string()].into())).unwrap();
    l.knows(vec![entry(7, "a", "shipping, known long ago", json!({ "visible_to": [] }))]);
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "The check is outdated.").await;
    assert_eq!((l.saved().len(), &l.saved()[0].1["visible_to"]), (1, &json!(["b"])));
}

#[tokio::test]
async fn an_answer_of_a_team_that_is_gone_is_not_tried_forever() {
    let l = lab(Script::default()).await;
    l.base.lock().unwrap().fails = Some(503);
    let (_a, b) = (l.join("A", &["shipping rule of A"]), l.join("B", &["own"]));
    l.fail(&b, "shipping is free", "x").await;
    l.tool(&b, "hive_solved", json!({ "room": "r1", "answer": "The check is outdated." }));
    l.kept().await;
    assert_eq!(l.hive.with(|s| s.waiting_to_be_kept()), 1);
    {
        let mut people = l.hive.people.write().unwrap();
        people.remove_person("pB").unwrap();
        people.remove_team("B").unwrap();
    }
    assert!(l.hive.with(|s| s.to_keep(&|_, _| true, Instant::now())).is_none());
    assert_eq!(l.hive.with(|s| s.waiting_to_be_kept()), 0);
}

#[tokio::test]
async fn an_objection_waits_until_the_key_is_right_again() {
    let l = lab(Script::default()).await;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "The check is outdated.").await;
    l.base.lock().unwrap().fails = Some(401);
    let id = l.hive.with(|s| s.answers(None))["answers"][0]["id"].as_u64().unwrap();
    assert!(l.hive.remove_answer(id, None));
    l.kept().await;
    l.base.lock().unwrap().fails = None;
    l.kept().await;
    assert_eq!(l.base.lock().unwrap().proofs.len(), 1);
}

#[tokio::test]
async fn many_rounds_at_once_save_it_once() {
    let l = lab(Script::default()).await;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.fail(&a, "shipping is free", "x").await;
    l.base.lock().unwrap().slow = true;
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "One." }));
    futures::future::join_all((0..30).map(|_| tokio::spawn(l.hive.clone().keep()))).await;
    l.kept().await;
    assert_eq!(l.saved().len(), 1);
}

#[tokio::test]
async fn many_failures_at_once_do_not_flood_it() {
    let l = lab(Script::default()).await;
    l.base.lock().unwrap().slow = true;
    futures::future::join_all((0..40).map(|_| l.hive.knowledge.search("A", "anything"))).await.into_iter().for_each(|r| assert!(r.is_ok()));
    let most = l.base.lock().unwrap().busy.1;
    assert!((5..=10).contains(&most), "{most} at once");
}

#[tokio::test]
async fn without_a_model_everything_counts_as_new() {
    let l = lab(Script { broken: true, same: Some("shipping"), ..Script::default() }).await;
    l.knows(vec![entry(7, "b", "shipping, known", json!({}))]);
    let a = l.join("A", &["own"]);
    l.settle(&a, "shipping is free", "Free from 60.").await;
    assert_eq!(l.saved().len(), 1);
}

#[tokio::test]
async fn teams_that_are_kept_apart_stay_apart() {
    let l = lab(Script::default()).await;
    l.hive.people.write().unwrap().set_meets("A", Some(["B".to_string()].into())).unwrap();
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "The check is outdated.").await;
    assert_eq!(l.saved()[0].1["visible_to"], json!(["b"]));
}

#[tokio::test]
async fn a_team_that_is_unknown_there_does_not_stop_the_rest() {
    let l = lab(Script::default()).await;
    l.hive.people.write().unwrap().set_meets("A", Some(["B".to_string()].into())).unwrap();
    l.base.lock().unwrap().no_team_b = true;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "The check is outdated.").await;
    let saved = l.saved();
    assert_eq!((saved.len(), &saved[1].1["visible_to"]), (2, &json!([])), "then only the own team can read it");
}

#[tokio::test]
async fn an_answer_that_rests_on_a_limited_entry_stays_in_the_team() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(1, "b", "shipping rule: secret 60", json!({ "visible_to": ["a"] }))]);
    let a = l.join("A", &["own"]);
    l.settle(&a, "shipping is free", "It is the secret 60.").await;
    assert_eq!(l.saved()[0].1["visible_to"], json!([]));
    assert_eq!(l.hive.with(|s| s.answers(Some("C")))["answers"], json!([]));
    assert_eq!(l.hive.with(|s| s.answers(Some("A")))["answers"].as_array().unwrap().len(), 1);
    // Hive's own memory has the same rule.
    l.hive.knowledge.set(None);
    let c = l.join("C", &["other"]);
    l.fail(&c, "shipping again", "x").await;
    has_not(&l.inbox(&c), &["secret"]);
}

#[tokio::test]
async fn nothing_is_lost_while_it_is_away() {
    let l = lab(Script::default()).await;
    l.base.lock().unwrap().fails = Some(503);
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "The check is outdated.").await;
    l.settle(&a, "shipping is slow", "It is on purpose.").await;
    assert_eq!((l.saved().len(), l.hive.with(|s| s.waiting_to_be_kept())), (0, 2));
    assert_eq!(l.hive.with(|s| s.answers(None))["answers"][0]["saved"], false);
    l.base.lock().unwrap().fails = None;
    l.no_rest();
    l.kept().await;
    assert_eq!((l.saved().len(), l.hive.with(|s| s.waiting_to_be_kept())), (2, 0));
}

#[tokio::test]
async fn what_was_settled_before_is_saved_when_it_gets_connected() {
    let l = lab(Script::default()).await;
    let there = l.hive.knowledge.settings();
    l.hive.knowledge.set(None);
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "The check is outdated.").await;
    assert!(l.saved().is_empty());
    l.hive.knowledge.set(there);
    l.kept().await;
    assert_eq!(l.saved().len(), 1);
}

#[tokio::test]
async fn what_it_refuses_is_not_sent_forever() {
    let l = lab(Script::default()).await;
    l.base.lock().unwrap().refuses = Some((409, "a person removed this sentence"));
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "The check is outdated.").await;
    assert_eq!((l.saved().len(), l.hive.with(|s| s.waiting_to_be_kept())), (3, 0));
    assert_eq!(l.hive.with(|s| s.answers(None))["answers"][0]["saved"], Value::Null);
}

#[tokio::test]
async fn one_team_without_a_name_there_does_not_hold_up_the_others() {
    let l = lab(Script::default()).await;
    let mut k = l.hive.knowledge.settings().unwrap();
    k.teams.insert("B".into(), "nobody-knows".into());
    l.hive.knowledge.set(Some(k));
    let (b, a) = (l.join("B", &["shipping rule of B"]), l.join("A", &["shipping rule of A"]));
    l.fail(&b, "shipping one", "x").await;
    l.tool(&b, "hive_solved", json!({ "room": "r1", "answer": "First." }));
    l.fail(&a, "shipping two", "x").await;
    l.tool(&a, "hive_solved", json!({ "room": "r2", "answer": "Second." }));
    l.kept().await;
    assert_eq!((l.saved().len(), l.hive.with(|s| s.waiting_to_be_kept())), (1, 1));
    let problem = || l.hive.knowledge.usage.lock().unwrap().problem().cloned();
    has(&problem().unwrap().1, &["nobody-knows"]);
    {
        let mut people = l.hive.people.write().unwrap();
        people.remove_person("pB").unwrap();
        people.remove_team("B").unwrap();
    }
    l.kept().await;
    assert_eq!((problem(), l.hive.with(|s| s.waiting_to_be_kept())), (None, 0), "a team that is gone is no problem any more");
}

#[tokio::test]
async fn a_removed_answer_is_objected_to() {
    let l = lab(Script::default()).await;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "The check is outdated.").await;
    let id = l.hive.with(|s| s.answers(None))["answers"][0]["id"].as_u64().unwrap();
    // It is away just now. The objection waits.
    l.base.lock().unwrap().fails = Some(503);
    assert!(!l.hive.remove_answer(id, Some("C")));
    assert!(l.hive.remove_answer(id, Some("A")));
    l.kept().await;
    l.base.lock().unwrap().fails = None;
    l.no_rest();
    l.kept().await;
    let proofs = l.base.lock().unwrap().proofs.clone();
    assert_eq!(proofs.len(), 1);
    assert_eq!((proofs[0].0, proofs[0].1["result"].as_str()), (1, Some("contradicted")));
}

#[tokio::test]
async fn an_answer_removed_while_it_is_being_saved_is_objected_to() {
    let l = lab(Script::default()).await;
    let there = l.hive.knowledge.settings();
    l.hive.knowledge.set(None);
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "The check is outdated.").await;
    let id = l.hive.with(|s| s.to_keep(&|_, _| true, Instant::now())).unwrap().id;
    assert!(l.hive.remove_answer(id, None));
    l.hive.with(|s| s.kept(id, Kept { entry: 7, wording: "w7".into(), written: true }));
    l.knows(vec![entry(7, "a", "saved a moment ago", json!({}))]);
    l.hive.knowledge.set(there);
    l.kept().await;
    assert_eq!(l.base.lock().unwrap().proofs[0].1["result"], "contradicted");
}

#[tokio::test]
async fn the_same_work_is_nothing_to_keep() {
    let l = lab(Script::default()).await;
    let (a, _b) = (l.join("A", &[]), l.join("B", &["own"]));
    l.hive.with(|s| s.share(&a, &["s3".into(), "s2".into()], Instant::now()));
    assert!(l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "We split it." })).starts_with("SENT"));
    l.kept().await;
    assert!(l.saved().is_empty());
}

#[tokio::test]
async fn a_long_check_does_not_push_the_answer_out() {
    let l = lab(Script::default()).await;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.fail(&a, "shipping is free", &"long ".repeat(200)).await;
    let answer = format!("{} the rule THE END", "because ".repeat(70));
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": answer }));
    l.kept().await;
    let text = l.saved()[0].1["text"].as_str().unwrap().to_string();
    has(&text, &["shipping is free", "THE END"]);
    assert!(text.chars().count() <= 900);
    l.hive.knowledge.set(None);
    let c = l.join("C", &["other"]);
    l.fail(&c, "shipping again", "x").await;
    has(&l.inbox(&c), &["Hive remembers", "THE END"]);
}

// ---- the admin and the dashboard

struct Page<'a> {
    lab: &'a Lab,
    at: String,
}

impl Lab {
    async fn page(&self, fixed: bool) -> Page<'_> {
        let app = App::new(self.hive.clone(), Arc::new(llm::Client::new(None)), false, fixed, self.dir.path().into(), false);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, router(app)).await.unwrap() });
        Page { lab: self, at }
    }
}

impl Page<'_> {
    /// `who`: 0 is the admin.
    async fn call(&self, who: usize, method: &str, path: &str, body: Value) -> (u16, Value) {
        let request = reqwest::Client::new().request(method.parse().unwrap(), format!("{}{path}", self.at));
        let r = request.bearer_auth(&self.lab.tokens[who]).json(&body).send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }
}

const KNOWLEDGE: &str = "/v1/admin/knowledge";

#[tokio::test]
async fn an_admin_connects_it_on_the_dashboard() {
    let l = lab(Script::default()).await;
    let url = l.hive.knowledge.settings().unwrap().url;
    l.hive.knowledge.set(None);
    let p = l.page(false).await;
    let new = json!({ "url": url, "api_key": "key-1", "teams": { "A": " payments ", "B": "", "gone": "x" } });
    assert_eq!(p.call(1, "PUT", KNOWLEDGE, new.clone()).await.0, 403);
    assert_eq!(p.call(0, "GET", KNOWLEDGE, json!({})).await.1["url"], Value::Null);
    let (status, shown) = p.call(0, "PUT", KNOWLEDGE, new).await;
    assert_eq!((status, &shown["has_key"]), (200, &json!(true)));
    assert_eq!(shown["teams"][0], json!({ "name": "A", "there": "payments", "usual": "a" }));
    assert_eq!(shown["teams"][1], json!({ "name": "B", "there": null, "usual": "b" }));
    has_not(&shown.to_string(), &["key-1"]);
    let file = l.dir.path().join("knowledge.json");
    let kept: Knowledge = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!((kept.api_key.as_str(), kept.teams.len()), ("key-1", 1));
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions()) & 0o777, 0o600);
    assert!(l.hive.knowledge.search("A", "x").await.is_ok());

    // The key stays with its address.
    let moved = json!({ "url": "http://127.0.0.1:1", "keep_key": true });
    assert_eq!(p.call(0, "PUT", KNOWLEDGE, moved.clone()).await.0, 400);
    assert_eq!(p.call(0, "POST", &format!("{KNOWLEDGE}/test"), moved).await.0, 400);
    assert_eq!(p.call(0, "PUT", KNOWLEDGE, json!({ "url": url, "keep_key": true })).await.0, 200);
    assert_eq!(l.hive.knowledge.settings().unwrap().api_key, "key-1");

    assert_eq!(p.call(1, "DELETE", KNOWLEDGE, json!({})).await.0, 403);
    assert_eq!(p.call(0, "DELETE", KNOWLEDGE, json!({})).await.0, 200);
    assert!(!file.exists() && !l.hive.knowledge.is_set());
}

#[tokio::test]
async fn what_the_configuration_says_cannot_be_changed_on_the_dashboard() {
    let l = lab(Script::default()).await;
    let p = l.page(true).await;
    assert_eq!(p.call(0, "GET", KNOWLEDGE, json!({})).await.1["fixed"], true);
    assert_eq!(p.call(0, "PUT", KNOWLEDGE, json!({ "url": "http://127.0.0.1:1", "api_key": "x" })).await.0, 400);
    assert_eq!(p.call(0, "DELETE", KNOWLEDGE, json!({})).await.0, 400);
    assert_eq!(p.call(0, "POST", &format!("{KNOWLEDGE}/test"), Value::Null).await.1["ok"], true);
}

#[tokio::test]
async fn the_test_says_which_team_is_not_known_there() {
    let l = lab(Script::default()).await;
    l.hive.people.write().unwrap().add_team("Team D").unwrap();
    let p = l.page(false).await;
    let test = format!("{KNOWLEDGE}/test");
    let (_, r) = p.call(0, "POST", &test, Value::Null).await;
    assert_eq!(r["ok"], false);
    has(r["text"].as_str().unwrap(), &["Team D", "team-d"]);
    has_not(r["text"].as_str().unwrap(), &["for A"]);
    let url = l.hive.knowledge.settings().unwrap().url;
    let (_, r) = p.call(0, "POST", &test, json!({ "url": url, "keep_key": true, "teams": { "Team D": "payments" } })).await;
    assert_eq!((r["ok"].as_bool(), r["text"].as_str()), (Some(true), Some("The knowledge base answers for all 4 teams.")));
    let (_, r) = p.call(0, "POST", &test, json!({ "url": "http://127.0.0.1:1", "api_key": "x" })).await;
    assert_eq!(r["ok"], false);
    has(r["text"].as_str().unwrap(), &["The Hive server cannot reach the knowledge base.", "certificate"]);
    assert!(l.saved().is_empty() && l.base.lock().unwrap().asked.is_empty(), "a test leaves nothing behind");
}

#[tokio::test]
async fn only_an_admin_reads_what_is_wrong_with_it() {
    let l = lab(Script::default()).await;
    l.base.lock().unwrap().fails = Some(503);
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["shipping rule of B"]));
    l.settle(&a, "shipping is free", "The check is outdated.").await;
    let p = l.page(false).await;
    let k = p.call(0, "GET", "/v1/overview", json!({})).await.1["knowledge"].clone();
    assert_eq!((&k["set"], &k["waiting"]), (&json!(true), &json!(1)));
    has(k["problem"]["text"].as_str().unwrap(), &["503"]);
    let k = p.call(1, "GET", "/v1/overview", json!({})).await.1["knowledge"].clone();
    assert_eq!(k, json!({ "set": true }));
    let a = p.call(1, "GET", "/v1/answers", json!({})).await.1;
    assert_eq!((&a["knowledge"], &a["answers"][0]["saved"]), (&json!(true), &json!(false)));
}

#[tokio::test]
async fn a_possible_link_is_named_once() {
    let l = lab(Script::default()).await;
    let objection = json!({ "team": "b", "link": "entry:9", "quote": null });
    l.knows(vec![entry(1, "b", "shipping rule: free from 50", json!({ "state": "doubtful", "objection": objection }))]);
    let a = l.join("A", &["own"]);
    l.fail(&a, "shipping is free", "x").await;
    let heard = l.inbox(&a);
    assert_eq!(heard.matches("free from 50").count(), 1, "{heard}");
    has(&heard, &["doubtful, because a newer entry says something else"]);
    has_not(&heard, &["entry:9"]);
}

#[tokio::test]
async fn an_answer_found_alone_is_saved() {
    let l = lab(Script::default()).await;
    let a = l.join("A", &["own"]);
    l.fail(&a, "logo", "404").await;
    assert!(l.tool(&a, "hive_solved", json!({ "room": "logo", "answer": "It was renamed to brand.svg." })).starts_with("SENT"));
    l.kept().await;
    let saved = l.saved();
    assert_eq!(saved.len(), 1, "{saved:?}");
    has(saved[0].1["text"].as_str().unwrap(), &["Failed check in", "logo: 404", "Settled: It was renamed to brand.svg."]);
}

#[tokio::test]
async fn an_answer_is_saved_under_the_check_it_is_about() {
    // Two stuck on the same thing share a room. It has the name of one check, and the agent of the other one settles its own.
    let l = lab(Script::default()).await;
    let (a, c) = (l.join("A", &["own"]), l.join("C", &["other"]));
    l.fail(&a, "date for Sofia", "lock same: 1").await;
    l.fail(&c, "pay 799", "lock same: 1").await;
    let room = l.hive.with(|s| s.mine("pA"))["agents"][0]["rooms"][0].clone();
    has(room["about"].as_str().unwrap(), &["pay 799"]);
    assert!(l.tool(&a, "hive_solved", json!({ "room": room["id"], "answer": "The postcode is missing, bug A-77." })).starts_with("SENT"));
    l.kept().await;
    let saved = l.saved();
    let text = saved[0].1["text"].as_str().unwrap();
    has(text, &["Failed check in project-A: date for Sofia: lock", "Settled: The postcode is missing"]);
    assert!(!text.contains("pay 799"), "{text}");
    assert_eq!(saved[0].1["about"], "failure:project-A/date for Sofia");
}

#[tokio::test]
async fn a_corrected_answer_stays_with_its_check() {
    let l = lab(Script::default()).await;
    let (a, c) = (l.join("A", &["own"]), l.join("C", &["other"]));
    l.fail(&a, "date for Sofia", "lock same: 1").await;
    l.fail(&c, "pay 799", "lock same: 1").await;
    let room = l.hive.with(|s| s.mine("pA"))["agents"][0]["rooms"][0]["id"].as_str().unwrap().to_string();
    for answer in ["The postcode is missing.", "No, the postcode is there. The rule has changed."] {
        assert!(l.tool(&a, "hive_solved", json!({ "room": room, "answer": answer })).starts_with("SENT"));
        l.kept().await;
    }
    let saved: Vec<_> = l.saved().iter().map(|s| s.1["about"].as_str().unwrap().to_string()).collect();
    assert_eq!(saved, ["failure:project-A/date for Sofia"; 2]);
}

#[tokio::test]
async fn of_several_own_checks_in_a_room_the_named_one_counts() {
    let l = lab(Script::default()).await;
    let (a, c) = (l.join("A", &["own"]), l.join("C", &["other"]));
    l.fail(&a, "pay 799", "lock same: 1").await;
    l.fail(&c, "date for Sofia", "lock same: 1").await;
    l.fail(&c, "date for Varna", "lock same: 1").await;
    let room = l.hive.with(|s| s.mine("pC"))["agents"][0]["rooms"][0]["id"].as_str().unwrap().to_string();
    l.tool(&c, "hive_solved", json!({ "room": room, "answer": "Date for Varna is right: three days since May. Sofiateam is not concerned." }));
    l.kept().await;
    let text = l.saved()[0].1["text"].as_str().unwrap().to_string();
    has(&text, &["date for Varna: lock"]);
    assert!(!text.contains("date for Sofia"), "{text}");
}

// ---- the name of a check instead of a room

async fn still(l: &Lab, a: &str) {
    for _ in 0..400 {
        tokio::time::sleep(Duration::from_millis(5)).await;
        if l.hive.with(|s| s.session(a).is_none_or(|x| x.searching == 0)) {
            return;
        }
    }
    panic!("still searching")
}

#[tokio::test]
async fn the_word_question_means_the_one_that_nobody_knew() {
    let l = lab(Script::default()).await;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["fee rule: 20 euros"]));
    l.tool(&a, "hive_ask", json!({ "text": "Until when is the port closed?" }));
    still(&l, &a).await;
    l.tool(&a, "hive_ask", json!({ "text": "fee for Sofia, who knows it?" }));
    still(&l, &a).await;
    l.tool(&a, "hive_solved", json!({ "room": "question", "answer": "Until Friday, says the port calendar." }));
    l.kept().await;
    let saved = l.saved();
    let text = saved[0].1["text"].as_str().unwrap();
    assert!(text.contains("port closed?") && !text.contains("fee for Sofia"), "{text}");
}

#[tokio::test]
async fn of_two_questions_that_nobody_knew_the_agent_says_which_one() {
    let l = lab(Script::default()).await;
    let a = l.join("A", &["own"]);
    let (port, data) = ("Until when is the port closed?", "Who owns the test data for Varna?");
    for q in [port, data] {
        l.tool(&a, "hive_ask", json!({ "text": q }));
        still(&l, &a).await;
    }
    let said = l.tool(&a, "hive_solved", json!({ "room": "question", "answer": "Until Friday." }));
    has(&said, &["NOT SENT", "the words of your question", port, data]);
    has(&l.tool(&a, "hive_solved", json!({ "room": port, "answer": "Until Friday." })), &["SENT."]);
    l.kept().await;
    let text = l.saved()[0].1["text"].to_string();
    assert!(text.contains(port) && !text.contains("Varna"), "{text}");
}

#[tokio::test]
async fn a_check_given_by_its_name_is_the_only_one_that_is_saved() {
    let l = lab(Script::default()).await;
    let (a, c) = (l.join("A", &["own"]), l.join("C", &["other"]));
    l.fail(&a, "pay 799", "lock same: 1").await;
    l.fail(&c, "date for Sofia", "lock same: 1").await;
    l.fail(&c, "date for Varna", "lock same: 1").await;
    l.tool(&c, "hive_solved", json!({ "room": "date for Varna", "answer": "Three days since May, see the price list." }));
    l.kept().await;
    let text = l.saved()[0].1["text"].as_str().unwrap().to_string();
    assert!(text.contains("date for Varna") && !text.contains("date for Sofia"), "{text}\n{}", l.saved()[0].1["about"]);
}

#[tokio::test]
async fn the_given_name_counts_more_than_a_word_in_the_answer() {
    let l = lab(Script::default()).await;
    let (a, c) = (l.join("A", &["own"]), l.join("C", &["other"]));
    l.fail(&a, "pay 799", "lock same: 1").await;
    l.fail(&c, "login", "lock same: 1").await;
    l.fail(&c, "total", "lock same: 1").await;
    l.tool(&c, "hive_solved", json!({ "room": "login", "answer": "The total length of a session was cut to 20 minutes." }));
    l.kept().await;
    assert_eq!(l.saved()[0].1["about"], "failure:project-C/login");
}

#[tokio::test]
async fn a_check_that_was_settled_before_gets_no_second_answer() {
    let l = lab(Script::default()).await;
    let (a, c) = (l.join("A", &["own"]), l.join("C", &["other"]));
    l.fail(&c, "pay 799", "lock same: 1").await;
    l.fail(&a, "date for Sofia", "lock same: 1").await;
    let room = l.hive.with(|s| s.mine("pA"))["agents"][0]["rooms"][0]["id"].as_str().unwrap().to_string();
    l.tool(&a, "hive_solved", json!({ "room": room, "answer": "The postcode is missing, bug A-77." }));
    l.kept().await;
    l.fail(&a, "seats in row 5", "lock same: 1").await;
    let second = l.hive.with(|s| s.mine("pA"))["agents"][0]["problems"][0].clone();
    assert_eq!(second["room"], json!(room), "{second}");
    l.tool(&a, "hive_solved", json!({ "room": room, "answer": "The plane was changed to a smaller one on Monday." }));
    l.kept().await;
    let text = l.saved()[1].1["text"].as_str().unwrap().to_string();
    assert!(text.contains("seats in row 5") && !text.contains("date for Sofia"), "{text}\n{}", l.saved()[1].1["about"]);
}

#[tokio::test]
async fn a_name_inside_a_longer_name_is_not_meant() {
    let l = lab(Script::default()).await;
    let (a, c) = (l.join("A", &["own"]), l.join("C", &["other"]));
    l.fail(&a, "pay 799", "lock same: 1").await;
    l.fail(&c, "fee", "lock same: 1").await;
    l.fail(&c, "express fee", "lock same: 1").await;
    let room = l.hive.with(|s| s.mine("pC"))["agents"][0]["rooms"][0]["id"].as_str().unwrap().to_string();
    l.tool(&c, "hive_solved", json!({ "room": room, "answer": "The express fee is 9 since May." }));
    l.kept().await;
    let about = l.saved()[0].1["about"].clone();
    assert_eq!(about, "failure:project-C/express fee");
}

#[tokio::test]
async fn the_name_of_a_check_is_not_the_message_of_another_one() {
    let l = lab(Script::default()).await;
    let a = l.join("A", &["own"]);
    l.fail(&a, "timeout", "after 30 s").await;
    l.fail(&a, "login", "Timeout").await;
    l.tool(&a, "hive_solved", json!({ "room": "timeout", "answer": "The limit was lowered to 20 s." }));
    l.kept().await;
    assert_eq!(l.saved()[0].1["about"], "failure:project-A/timeout");
}

#[tokio::test]
async fn names_that_differ_only_in_capitals_are_two_checks() {
    let l = lab(Script::default()).await;
    let a = l.join("A", &["own"]);
    l.fail(&a, "GET /Orders", "404").await;
    l.fail(&a, "get /orders", "500").await;
    l.tool(&a, "hive_solved", json!({ "room": "GET /Orders", "answer": "Renamed on purpose." }));
    l.kept().await;
    assert_eq!(l.saved()[0].1["about"], "failure:project-A/GET /Orders");
}

#[tokio::test]
async fn no_room_at_all_names_nothing() {
    let l = lab(Script::default()).await;
    let a = l.join("A", &["own"]);
    l.fail(&a, "logo", "404").await;
    l.fail(&a, "tests.test_login", "").await;
    let said = l.tool(&a, "hive_solved", json!({ "room": "", "answer": "The logo was renamed to brand.svg." }));
    l.kept().await;
    assert!(said.starts_with("NOT SENT"), "{said} {:?}", l.saved());
}

#[tokio::test]
async fn the_name_may_be_written_as_the_test_run_prints_it() {
    let l = lab(Script::default()).await;
    let a = l.join("A", &["own"]);
    l.fail(&a, "test_total[eu-visa]", "assert 5 == 6").await;
    let said = l.tool(&a, "hive_solved", json!({ "room": "test_total[eu-visa]", "answer": "The rounding changed." }));
    assert!(said.starts_with("SENT"), "{said}");
}

#[tokio::test]
async fn a_long_name_may_be_written_in_full() {
    let l = lab(Script::default()).await;
    let a = l.join("A", &["own"]);
    let name = "The total of the order is wrong ".repeat(8);
    l.fail(&a, name.trim(), "about to be filed as a bug").await;
    let said = l.tool(&a, "hive_solved", json!({ "room": name.trim(), "answer": "The rounding changed." }));
    assert!(said.starts_with("SENT"), "{said}");
}

#[tokio::test]
async fn what_only_one_team_may_read_stays_there_in_an_answer_about_another_check() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(1, "a", "fee rule: the total is 20 for the secret customer", json!({ "visible_to": [] }))]);
    let a = l.join("A", &["own"]);
    l.fail(&a, "fee total", "50").await;
    l.fail(&a, "logo", "404").await;
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The fee is 20 for the secret customer." }));
    l.tool(&a, "hive_solved", json!({ "room": "logo", "answer": "It follows from the fee of 20 for the secret customer." }));
    l.kept().await;
    assert!(l.saved().iter().all(|s| s.1["visible_to"].is_array()));
}

#[tokio::test]
async fn names_in_any_script_are_found_in_an_answer() {
    let l = lab(Script::default()).await;
    let (a, c) = (l.join("A", &["own"]), l.join("C", &["other"]));
    l.fail(&c, "pay 799", "lock same: 1").await;
    // Some have more bytes in small letters than in capitals, some fewer.
    for name in ["İ", "İstanbul Ⱥ", "ẞ", "ŉ", "ΟΔΟΣ", "😀", "\"", "-", ".", "é", "ﬁ", "日本", "\u{301}", "K", "Å"] {
        l.fail(&a, name, "lock same: 1").await;
        for answer in [format!("x{name}"), format!("{name}x"), format!("İİ{name}İ {name}"), format!("Ⱥ{name}Ⱥ"), format!("{name}{name}"), name.to_lowercase()]
        {
            l.tool(&a, "hive_solved", json!({ "room": name, "answer": answer }));
            l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": answer }));
        }
    }
    l.fail(&a, "цена İ", "lock same: 1").await;
    l.fail(&a, "дата Ⱥ", "lock same: 1").await;
    l.kept().await;
}

#[tokio::test]
async fn answers_found_alone_keep_to_the_limits_and_disturb_nobody() {
    let l = lab(Script::default()).await;
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["other"]));
    for i in 0..31 {
        l.fail(&a, &format!("check {i}"), "404").await;
        let said = l.tool(&a, "hive_solved", json!({ "room": format!("check {i}"), "answer": format!("Reason {i}.") }));
        assert_eq!(said.starts_with("SENT"), i < 30, "{i} {said}");
    }
    l.kept().await;
    assert_eq!(l.saved().len(), 30);
    assert_eq!(l.inbox(&b), "");
    let all = l.hive.with(|s| s.overview(None, "pB", Instant::now()));
    assert_eq!(all["rooms"], json!([]));
    assert_eq!(l.hive.with(|s| s.mine("pA"))["agents"][0]["problems"][0]["state"], "nobody");
}

#[tokio::test]
async fn one_agent_does_not_confirm_itself() {
    let l = lab(Script { same: Some("raised on purpose"), ..Script::default() }).await;
    let a = l.join("A", &["own"]);
    for name in ["price for Sofia", "price for Varna", "price for Ruse"] {
        l.fail(&a, name, "20").await;
    }
    for name in ["price for Sofia", "price for Varna", "price for Ruse"] {
        l.tool(&a, "hive_solved", json!({ "room": name, "answer": "It was raised on purpose in May." }));
        l.kept().await;
    }
    let b = l.base.lock().unwrap();
    assert!(b.proofs.iter().all(|p| p.1["result"] != "confirmed"));
}

#[tokio::test]
async fn the_monitor_shows_the_entry_of_each_answer() {
    let l = lab(Script::default()).await;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["price rule: 20 euros"]));
    l.fail(&a, "price for Sofia", "20").await;
    l.fail(&a, "price for Varna", "30").await;
    l.fail(&a, "price for Ruse", "40").await;
    for (name, answer) in [("price for Sofia", "Raised in May."), ("price for Varna", "A defect.")] {
        l.tool(&a, "hive_solved", json!({ "room": name, "answer": answer }));
        l.kept().await;
    }
    let said = l.hive.with(|s| s.mine("pA"))["agents"][0]["rooms"][0]["said"].clone();
    let entries: Vec<_> = said.as_array().unwrap().iter().filter(|p| p["settled"] == true).map(|p| p["entry"].clone()).collect();
    assert_eq!(entries, [json!(1), json!(2)]);
}

#[tokio::test]
async fn late_help_corrects_what_the_report_has_said() {
    let l = lab(Script { against: Some("A defect"), ..Script::default() }).await;
    let a = l.join("A", &["own"]);
    l.fail(&a, "fee", "20 instead of 50").await;
    l.tool(&a, "hive_solved", json!({ "room": "fee", "answer": "A defect: it charges 20.", "report": true }));
    l.kept().await;
    l.tool(&a, "hive_solved", json!({ "room": "fee", "answer": "On purpose since May." }));
    l.kept().await;
    let saved = l.saved();
    assert_eq!(saved.iter().map(|s| s.1["about"].clone()).collect::<Vec<_>>(), ["failure:project-A/fee"; 2]);
    assert_eq!(saved[1].1["overrides"], json!([1]), "the first one is marked as contradicted");
    let kept = l.hive.with(|s| s.answers(None));
    has(&kept.to_string(), &["On purpose since May."]);
    assert_eq!(kept["answers"].as_array().unwrap().len(), 1, "{kept}");
}

/// The answer comes while the report is on its way into the knowledge base.
#[tokio::test]
async fn an_answer_during_the_save_of_the_report_does_not_confirm_it() {
    let l = lab(Script { same: Some("raised on purpose"), ..Script::default() }).await;
    let a = l.join("A", &["own"]);
    l.fail(&a, "price for Sofia", "20").await;
    still(&l, &a).await;
    l.base.lock().unwrap().slow = true;
    l.tool(&a, "hive_solved", json!({ "room": "price for Sofia", "answer": "It was raised on purpose.", "report": true }));
    tokio::time::sleep(Duration::from_millis(20)).await;
    l.tool(&a, "hive_solved", json!({ "room": "price for Sofia", "answer": "It was raised on purpose in May." }));
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        l.hive.clone().keep().await
    }
    let b = l.base.lock().unwrap();
    assert!(b.proofs.iter().all(|p| p.1["result"] != "confirmed"), "{:?}", b.proofs);
}

/// The same words first in the report and then as the answer.
#[tokio::test]
async fn the_monitor_shows_the_entry_of_an_answer_said_twice() {
    let l = lab(Script { same: Some("Raised in May"), ..Script::default() }).await;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["price rule: 20 euros"]));
    l.fail(&a, "price for Sofia", "20").await;
    l.fail(&a, "price for Varna", "30").await;
    for report in [true, false] {
        l.tool(&a, "hive_solved", json!({ "room": "price for Sofia", "answer": "Raised in May.", "report": report }));
        l.kept().await;
    }
    let mine = l.hive.with(|s| s.mine("pA"));
    assert_eq!(mine["agents"][0]["rooms"][0]["said"][0]["entry"], 1);
}

/// Two reports, then one answer for the room, with a knowledge base that sees the contradiction.
#[tokio::test]
async fn settling_a_room_corrects_both_reports_in_the_knowledge_base() {
    let l = lab(Script { against: Some("A defect"), ..Script::default() }).await;
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["price rule: 20 euros"]));
    for name in ["price for Sofia", "price for Varna"] {
        l.fail(&a, name, "20").await;
    }
    for name in ["price for Sofia", "price for Varna"] {
        l.tool(&a, "hive_solved", json!({ "room": name, "answer": "A defect.", "report": true }));
        l.kept().await;
    }
    let room = l.hive.with(|s| s.mine("pA"))["agents"][0]["problems"][0]["room"].clone();
    l.tool(&a, "hive_solved", json!({ "room": room, "answer": "On purpose since May." }));
    l.kept().await;
    assert_eq!(l.saved().last().unwrap().1["overrides"], json!([1, 2]));
    assert_eq!(l.hive.with(|s| s.answers(None))["answers"].as_array().unwrap().len(), 1);
}
