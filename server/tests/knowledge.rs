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
    search::{Asker, Card, Hit, Hits, Kind, Search, Trouble, Verdict},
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
        let verdict = at(self.same).map(Verdict::Same).or(at(self.against).map(Verdict::Contradicts)).unwrap_or(Verdict::New);
        Box::pin(async move { if self.broken { Err(Problem::Missing) } else { Ok(verdict) } })
    }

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
        "Failed check in project-A: shipping is free: expected 0, received 4.90. Settled: The check is outdated. It rests on: B team: shipping rule: free from 60"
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
    has(e["text"].as_str().unwrap(), &["Question in project-A: Which limit is right? Settled: 60. It rests on: B team"]);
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
    let id = l.hive.with(|s| s.to_keep(&|_, _| true)).unwrap().id;
    assert!(l.hive.remove_answer(id, None));
    l.hive.with(|s| s.kept(id, 7, "w7".into()));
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
    assert_eq!((r["ok"].as_bool(), r["text"].as_str()), (Some(false), Some("The knowledge base cannot be reached.")));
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
