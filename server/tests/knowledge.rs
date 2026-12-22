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
    config::Knowledge,
    engine::Hive,
    knowledge::{Client, Fault, NewEntry, Proof},
    llm::{Look, Problem},
    people::People,
    search::{Asker, Card, Hit, Hits, Kind, Search, Trouble},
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
    hangs: bool,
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
    let mut base = base.lock().unwrap();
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
    assert_eq!(found[1].objection.as_deref(), Some("entry:7"));
    let e = &found[0];
    assert_eq!((e.id, e.team.as_str(), e.text.as_str(), e.wording.as_str()), (7, "b", "the limit (is) 500", "w7"));
    assert_eq!(
        (e.doubtful, e.objection.as_deref(), e.confirmed.as_str(), e.limited.as_deref()),
        (true, Some("it is 600"), "2026-12-20", Some(&["a".to_string()][..]))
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
}

impl Search for Script {
    fn same_work<'a>(&'a self, _: &'a Card, others: &'a [Card]) -> BoxFuture<'a, Result<Vec<String>, Problem>> {
        Box::pin(async { Ok(others.iter().filter(|c| c.working_on.contains("together")).map(|c| c.id.clone()).collect()) })
    }

    fn fits<'a>(&'a self, askers: &'a [Asker], cards: &'a [Card], _: Look, _: bool) -> BoxFuture<'a, Result<Hits, Problem>> {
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
    _dir: tempfile::TempDir,
}

async fn lab(script: Script) -> Lab {
    let dir = tempfile::tempdir().unwrap();
    let mut people = People::open(dir.path()).unwrap();
    for t in ["A", "B", "C"] {
        people.add_team(t).unwrap();
        people.add_person(&format!("p{t}"), t, t == "A").unwrap();
    }
    let hive = Hive::new(people, Arc::new(script), Duration::from_secs(3600), Duration::from_secs(3));
    let (at, base) = base().await;
    hive.knowledge.set(Some(settings(at)));
    Lab { hive, base, _dir: dir }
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
    has(&l.inbox(&a), &["Room r1", "- The knowledge base (B team, last confirmed on 2026-12-20): \"shipping rule: free from 60\""]);
    has_not(&l.inbox(&a), &["slow", "Nobody found"]);
    assert_eq!(l.inbox(&b), "", "nobody is disturbed for something that is written down");
    let base = l.base.lock().unwrap();
    assert_eq!(base.asked.len(), 1);
    assert_eq!((base.asked[0].0.as_str(), base.asked[0].1["question"].as_str().unwrap()), ("a", "shipping is free: expected 0, received 4.90"));
    let seen = l.hive.with(|s| s.mine("pA"));
    assert_eq!(seen["agents"][0]["rooms"][0]["knows"][0]["from"], "Knowledge base");
    assert_eq!(l.hive.with(|s| s.overview(None, "pA"))["results"]["kept"], 1);
}

#[tokio::test]
async fn a_possible_link_there_names_nobody_to_ask() {
    let l = lab(Script::default()).await;
    l.knows(vec![entry(2, "other-team", "shipping maybe slow", json!({ "check_again": true }))]);
    let a = l.join("A", &["own"]);
    l.fail(&a, "shipping is free", "x").await;
    has(&l.inbox(&a), &["Only possible links", "(other-team, last confirmed on 2026-12-20, to be checked again)", "hive_ask", "hive_solved, room \"r1\""]);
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
    let l = lab(Script { broken: true }).await;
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
