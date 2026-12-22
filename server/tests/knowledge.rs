//! Hive with a knowledge base, a small web server in its place.
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use hive_server::{
    config::Knowledge,
    knowledge::{Client, Fault, NewEntry, Proof},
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
    let found: Vec<_> = base.entries.iter().filter(|e| may_read(e, &team) && words.iter().any(|w| e["text"].as_str().unwrap().to_lowercase().contains(w))).cloned().collect();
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
        .route("/v1/entries", post(save).get(|State(b): State<Shared>, h: HeaderMap| async move { enter(&b, &h).await.map(|_| Json(json!({ "entries": [] }))) }))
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
    ];
    let c = Client::new(Some(settings(at)));
    let found = c.search("A", "limit: expected 500").await.unwrap();
    assert_eq!(found.len(), 1, "an open question is no answer");
    let e = &found[0];
    assert_eq!((e.id, e.team.as_str(), e.text.as_str(), e.wording.as_str()), (7, "b", "the limit (is) 500", "w7"));
    assert_eq!((e.doubtful, e.objection.as_deref(), e.confirmed.as_str(), e.limited.as_deref()), (true, Some("it is 600"), "2026-12-20", Some(&["a".to_string()][..])));
    let saved = c.save("Team P", &new_entry()).await.unwrap();
    assert_eq!(saved.1, format!("w{}", saved.0));
    let b = b.lock().unwrap();
    assert_eq!((b.asked[0].0.as_str(), b.saved[0].0.as_str()), ("a", "payments"));
    assert_eq!(b.saved[0].1, json!({ "kind": "solved", "about": "failure:shop/total", "text": "Failed check: total. Settled: the limit is 500.", "proof": { "proof": "person", "link": "hive:r1-5" } }));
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
