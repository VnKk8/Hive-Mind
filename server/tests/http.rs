//! The whole server over real HTTP, with a small web server in the place of the model.
use axum::{Json, Router, extract::State, http::HeaderMap, routing::post};
use futures::StreamExt;
use hive_server::{
    api::{App, router},
    config::Llm,
    engine::Hive,
    llm,
    people::People,
};
use reqwest::{Client, Method, StatusCode};
use rmcp::{
    ServiceExt,
    model::CallToolRequestParams,
    transport::{StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

async fn listen(app: Router) -> SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    at
}

type Seen = Arc<Mutex<Vec<(HeaderMap, Value)>>>;

/// Says that every line with the word "rule" explains every problem, and wraps the answer like real models do.
async fn model() -> (SocketAddr, Seen) {
    let seen = Seen::default();
    let app = Router::new().route("/v1/chat/completions", post(|State(seen): State<Seen>, h: HeaderMap, Json(b): Json<Value>| async move {
        let prompt = b["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
        seen.lock().unwrap().push((h, b));
        Json(json!({ "choices": [{ "message": { "content": format!("<think>hm</think>```json\n{}\n```", answer(&prompt)) } }], "usage": { "total_tokens": 10 } }))
    })).with_state(seen.clone());
    (listen(app).await, seen)
}

/// The keys of all lines with "rule" and of all problems, taken from the question itself. Everybody who works on refunds does the same.
/// A question with the word "again" is about the first open problem.
fn answer(prompt: &str) -> Value {
    if prompt.starts_with("An agent has these problems open") {
        return json!({ "answer": { "closest": "", "asked": "", "case": "", "number": u8::from(prompt.contains("again")) } });
    }
    if prompt.starts_with("Agents at work") {
        let same: Vec<_> = prompt.lines().filter(|l| l.contains("refund")).filter_map(|l| l.strip_prefix('[')?.split_once(']')).map(|l| l.0).collect();
        return json!({ "close": {}, "same": same });
    }
    let rules: Vec<_> =
        prompt.lines().filter(|l| l.contains("knows:") && l.contains("rule")).filter_map(|l| l.strip_prefix('(')?.split_once(')')).map(|l| l.0).collect();
    let fits: serde_json::Map<_, _> = prompt
        .lines()
        .filter_map(|l| l.strip_prefix("- s")?.split_once(':'))
        .filter(|l| l.0.contains("/p"))
        .map(|l| (format!("s{}", l.0), json!({ "exact": rules, "maybe": [] })))
        .collect();
    json!({ "lines": {}, "fits": fits })
}

struct Lab {
    at: String,
    tokens: HashMap<&'static str, String>,
    http: Client,
    seen: Seen,
    hive: Arc<Hive>,
    dir: tempfile::TempDir,
}

async fn lab(with_model: bool) -> Lab {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let (model, seen) = model().await;
    let dir = tempfile::tempdir().unwrap();
    let mut people = People::open(dir.path()).unwrap();
    let mut tokens = HashMap::new();
    for (n, t, admin) in [("ann", "A", true), ("ben", "B", false), ("cat", "C", false)] {
        people.add_team(t).unwrap();
        tokens.insert(n, people.add_person(n, t, admin).unwrap());
    }
    let client = Arc::new(llm::Client::new(with_model.then(|| Llm::new(&format!("http://{model}/v1"), "small", "key-1"))));
    let hive = Hive::new(people, client.clone(), Duration::from_secs(60), Duration::from_millis(500));
    let at = listen(router(App::new(hive.clone(), client, false, false, dir.path().into(), false))).await;
    Lab { at: format!("http://{at}"), tokens, http: Client::new(), seen, hive, dir }
}

impl Lab {
    async fn call(&self, who: &str, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let r =
            self.http.request(method, format!("{}{path}", self.at)).bearer_auth(self.tokens.get(who).map_or("wrong", |t| t)).json(&body).send().await.unwrap();
        (r.status(), r.json().await.unwrap_or(Value::Null))
    }
    async fn post(&self, who: &str, path: &str, body: Value) -> (StatusCode, Value) {
        self.call(who, Method::POST, path, body).await
    }
    async fn open(&self, who: &str) -> String {
        self.post(who, "/v1/sessions", json!({ "client": format!("pc-{who}"), "project": "shop" })).await.1["session"].as_str().unwrap().into()
    }
    /// Everything that arrives on the stream until the text is there.
    async fn hear(&self, who: &str, text: &str) -> Vec<Value> {
        let r = self.http.get(format!("{}/v1/stream?client=pc-{who}", self.at)).bearer_auth(&self.tokens[who]).send().await.unwrap();
        let (mut body, mut all) = (r.bytes_stream(), String::new());
        tokio::time::timeout(Duration::from_secs(5), async {
            while !all.contains(text) {
                all += std::str::from_utf8(&body.next().await.unwrap().unwrap()).unwrap()
            }
        })
        .await
        .unwrap_or_else(|_| panic!("never heard {text}: {all}"));
        all.lines().filter_map(|l| l.strip_prefix("data:")).filter_map(|l| serde_json::from_str(l).ok()).collect()
    }
}

#[tokio::test]
async fn nobody_without_a_token() {
    let l = lab(true).await;
    for (m, p) in [
        (Method::GET, "/v1/me"),
        (Method::GET, "/v1/overview"),
        (Method::GET, "/v1/mine"),
        (Method::POST, "/v1/mine/s1/take-back"),
        (Method::GET, "/v1/answers"),
        (Method::DELETE, "/v1/answers/1"),
        (Method::POST, "/v1/sessions"),
        (Method::GET, "/v1/stream?client=x"),
        (Method::POST, "/mcp"),
        (Method::GET, "/v1/admin/people"),
    ] {
        assert_eq!(l.call("nobody", m, p, json!({})).await.0, StatusCode::UNAUTHORIZED, "{p}");
    }
    for p in ["/v1/admin/people", "/v1/admin/llm"] {
        assert_eq!(l.call("ben", Method::GET, p, json!({})).await.0, StatusCode::FORBIDDEN, "{p}")
    }
    assert_eq!(l.post("ben", "/v1/admin/people/ben/token", json!({})).await.0, StatusCode::FORBIDDEN);
    assert_eq!(l.http.get(format!("{}/healthz", l.at)).send().await.unwrap().status(), StatusCode::OK);
}

#[tokio::test]
async fn nobody_touches_the_session_of_somebody_else() {
    let l = lab(true).await;
    let id = l.open("ann").await;
    for (m, p) in [
        (Method::DELETE, String::new()),
        (Method::POST, "/tools/hive_ask".into()),
        (Method::POST, "/problems".into()),
        (Method::POST, "/progress".into()),
        (Method::POST, "/last-look".into()),
    ] {
        let (status, body) = l.call("ben", m, &format!("/v1/sessions/{id}{p}"), json!({ "problems": [], "steps": 1 })).await;
        assert_eq!((status, body["error"].as_str()), (StatusCode::NOT_FOUND, Some("unknown_session")), "{p}");
    }
    assert_eq!(l.post("ann", &format!("/v1/sessions/{id}/progress"), json!({ "steps": 1 })).await.0, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_question_travels_to_a_colleague_and_back() {
    let l = lab(true).await;
    let (a, b) = (l.open("ann").await, l.open("ben").await);
    l.post("ben", &format!("/v1/sessions/{b}/tools/hive_profile"), json!({ "working_on": "fees", "learned": ["the fee rule is 20"] })).await;
    assert_eq!(
        l.post("ann", &format!("/v1/sessions/{a}/problems"), json!({ "problems": [{ "name": "fee", "text": "expected 50, received 20" }] })).await.0,
        StatusCode::NO_CONTENT
    );
    let heard = l.hear("ann", "the fee rule is 20").await;
    let found = heard.iter().find(|m| m["text"].as_str().unwrap_or_default().contains("the fee rule is 20")).unwrap();
    assert_eq!((found["type"].as_str(), found["session"].as_str(), found["room"].as_str()), (Some("message"), Some(a.as_str()), Some("r1")));
    // Not marked as read: it comes again with the next connection, with the same number.
    let again = l.hear("ann", "the fee rule is 20").await;
    assert!(again.iter().any(|m| m["id"] == found["id"]));
    let seen: Vec<_> = again.iter().map(|m| m["id"].clone()).collect();
    l.post("ann", &format!("/v1/sessions/{a}/progress"), json!({ "steps": 2, "seen": seen })).await;
    let text = l.post("ben", &format!("/v1/sessions/{b}/tools/hive_say"), json!({ "room": "r1", "text": "covers every shop" })).await.1["text"].clone();
    assert_eq!(text, "SENT.");
    let (_, news) = l.post("ann", &format!("/v1/sessions/{a}/last-look"), json!({})).await;
    let texts: Vec<_> = news["messages"].as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap()).collect();
    assert!(texts.len() == 2 && texts[0].contains("covers every shop") && texts[1].contains("Not settled yet: room r1"), "{news}");
    let calls = l.seen.lock().unwrap();
    assert_eq!(calls[0].0["authorization"], "Bearer key-1");
    assert_eq!(calls[0].1["model"], "small");
}

#[tokio::test]
async fn a_question_about_an_open_problem_travels_into_its_room() {
    let l = lab(true).await;
    let (a, b) = (l.open("ann").await, l.open("ben").await);
    l.post("ben", &format!("/v1/sessions/{b}/tools/hive_profile"), json!({ "working_on": "fees", "learned": ["the fee rule is 20"] })).await;
    l.post("ann", &format!("/v1/sessions/{a}/problems"), json!({ "problems": [{ "name": "fee", "text": "expected 50, received 20" }] })).await;
    l.hear("ann", "the fee rule is 20").await;
    let text = "Who changed the fee, again?";
    assert!(l.post("ann", &format!("/v1/sessions/{a}/tools/hive_ask"), json!({ "text": text })).await.1["text"].as_str().unwrap().starts_with("SENT."));
    let heard = l.hear("ben", text).await;
    assert!(heard.iter().any(|m| m["room"] == "r1" && m["text"].as_str().unwrap().contains(text)), "{heard:?}");
    let calls = l.seen.lock().unwrap();
    let held = calls.iter().map(|c| c.1["messages"][1]["content"].as_str().unwrap()).find(|p| p.starts_with("An agent has these problems open")).unwrap();
    assert!(held.contains("1. fee: expected 50, received 20") && held.contains("Who changed the fee, again?"), "{held}");
}

#[tokio::test]
async fn the_same_work_is_found_through_the_model() {
    let l = lab(true).await;
    let (a, b) = (l.open("ann").await, l.open("ben").await);
    l.post("ben", &format!("/v1/sessions/{b}/tools/hive_profile"), json!({ "working_on": "refund tests", "learned": [] })).await;
    l.post("ann", &format!("/v1/sessions/{a}/tools/hive_profile"), json!({ "working_on": "the new refund flow", "learned": [] })).await;
    l.hear("ann", "You are in room r1").await;
    l.hear("ben", "the new refund flow").await;
    assert!(l.seen.lock().unwrap().len() <= 2, "at most one question for each profile");
    let mine = l.call("ben", Method::GET, "/v1/mine", Value::Null).await.1;
    assert_eq!(mine["agents"][0]["rooms"][0]["work"], true, "{mine}");
}

#[tokio::test]
async fn a_new_token_ends_the_old_one() {
    let l = lab(true).await;
    let id = l.open("ben").await;
    let r = l.http.get(format!("{}/v1/stream?client=pc-ben", l.at)).bearer_auth(&l.tokens["ben"]).send().await.unwrap();
    let fresh = l.post("ann", "/v1/admin/people/ben/token", json!({})).await.1["token"].as_str().unwrap().to_string();
    assert!(tokio::time::timeout(Duration::from_secs(5), r.bytes()).await.is_ok(), "the open stream ends");
    assert_eq!(l.call("ben", Method::GET, "/v1/me", json!({})).await.0, StatusCode::UNAUTHORIZED);
    let me: Value = l.http.get(format!("{}/v1/me", l.at)).bearer_auth(&fresh).send().await.unwrap().json().await.unwrap();
    assert_eq!(me["team"], "B");
    assert!(l.hive.with(|s| s.session(&id).is_some()), "the work goes on with the new token");
}

#[tokio::test]
async fn the_dashboard_cookie_cannot_be_used_by_another_website() {
    let l = lab(true).await;
    let login = l.http.post(format!("{}/v1/login", l.at)).json(&json!({ "token": l.tokens["ann"] })).send().await.unwrap();
    let set = login.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict") && !set.contains(&l.tokens["ann"]), "{set}");
    let cookie = set.split(';').next().unwrap().to_string();
    let send = |path: &str, own: bool, post: bool| {
        let url = format!("{}{path}", l.at);
        let r = if post { l.http.post(url).json(&json!({ "name": "New" })) } else { l.http.get(url) }.header("cookie", &cookie);
        async move { if own { r.header("x-hive", "dashboard") } else { r }.send().await.unwrap().status() }
    };
    assert_eq!(send("/v1/me", false, false).await, StatusCode::OK);
    assert_eq!(send("/v1/admin/teams", false, true).await, StatusCode::UNAUTHORIZED);
    assert_eq!(send("/v1/admin/teams", true, true).await, StatusCode::OK);
    assert_eq!(send("/v1/logout", true, true).await, StatusCode::NO_CONTENT);
    assert_eq!(send("/v1/me", false, false).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_key_of_the_model_never_comes_back_and_never_moves() {
    let l = lab(false).await;
    let model = l.at.clone();
    let set = |url: &str, key: &str, keep: bool| {
        let b = json!({ "url": url, "model": "m", "api_key": key, "keep_key": keep });
        async { l.call("ann", Method::PUT, "/v1/admin/llm", b).await }
    };
    assert_eq!(set(&format!("{model}/v1"), "secret-key", false).await.0, StatusCode::OK);
    let shown = l.call("ann", Method::GET, "/v1/admin/llm", json!({})).await.1;
    assert!(shown["has_key"] == true && !shown.to_string().contains("secret-key"));
    assert!(std::fs::read_to_string(l.dir.path().join("llm.json")).unwrap().contains("secret-key"));
    // Somebody who takes over an admin's browser cannot send the key to an address of their own.
    let (status, body) = set("http://other.example/v1", "", true).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, _) = l.post("ann", "/v1/admin/llm/test", json!({ "url": "http://other.example/v1", "model": "m", "keep_key": true })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(set("ftp://x", "", false).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn pages_are_there_and_locked_down() {
    let l = lab(true).await;
    for p in ["/", "/dashboard.js", "/words.js", "/dashboard.css", "/clients/opencode.js"] {
        let r = l.http.get(format!("{}{p}", l.at)).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{p}");
        assert!(r.headers()["content-security-policy"].to_str().unwrap().contains("default-src 'none'"));
        assert_eq!(r.headers()["x-content-type-options"], "nosniff");
    }
    assert!(Path::new(env!("CARGO_MANIFEST_DIR")).join("../clients/dist/opencode.js").exists());
}

#[tokio::test]
async fn mcp_programs_use_the_same_rooms() {
    let l = lab(true).await;
    let connect = |who: &'static str| {
        let config = StreamableHttpClientTransportConfig::with_uri(format!("{}/mcp", l.at)).auth_header(l.tokens[who].clone());
        async move { ().serve(StreamableHttpClientTransport::from_config(config)).await.unwrap() }
    };
    let (a, b) = (connect("ann").await, connect("ben").await);
    let names: Vec<_> = a.list_all_tools().await.unwrap().iter().map(|t| t.name.to_string()).collect();
    assert_eq!(names.len(), 6, "{names:?}");
    assert!(a.peer_info().unwrap().instructions.as_ref().unwrap().contains("hive_messages with wait_seconds 45"));
    let call = |to: &rmcp::service::RunningService<rmcp::RoleClient, ()>, tool: &'static str, input: Value| {
        let peer = to.peer().clone();
        async move {
            serde_json::to_value(peer.call_tool(CallToolRequestParams::new(tool).with_arguments(input.as_object().unwrap().clone())).await.unwrap()).unwrap()["content"][0]["text"].as_str().unwrap().to_string()
        }
    };
    assert_eq!(
        call(&b, "hive_profile", json!({ "working_on": "fees", "learned": ["the fee rule is 20"] })).await,
        "SAVED. When you have run your checks, report every one that failed with hive_failed before you look for the cause."
    );
    assert!(call(&a, "hive_ask", json!({ "text": "why is the fee 20?" })).await.starts_with("SENT."));
    let heard = call(&a, "hive_messages", json!({ "wait_seconds": 5 })).await;
    assert!(heard.contains("room r1") && heard.contains("the fee rule is 20"), "{heard}");
    assert!(call(&b, "hive_say", json!({ "room": "r1", "text": "since Monday" })).await.contains("why is the fee 20?"), "waiting messages come along");
    assert!(call(&a, "hive_messages", json!({})).await.contains("since Monday"));
    assert_eq!(call(&a, "hive_messages", json!({})).await, "Nothing new.");
}

#[tokio::test]
async fn mcp_programs_report_failed_checks_themselves() {
    let l = lab(true).await;
    let connect = |who: &'static str| {
        let config = StreamableHttpClientTransportConfig::with_uri(format!("{}/mcp", l.at)).auth_header(l.tokens[who].clone());
        async move { ().serve(StreamableHttpClientTransport::from_config(config)).await.unwrap() }
    };
    let (a, b) = (connect("ann").await, connect("ben").await);
    let call = |to: &rmcp::service::RunningService<rmcp::RoleClient, ()>, tool: &'static str, input: Value| {
        let peer = to.peer().clone();
        async move {
            serde_json::to_value(peer.call_tool(CallToolRequestParams::new(tool).with_arguments(input.as_object().unwrap().clone())).await.unwrap()).unwrap()["content"][0]["text"].as_str().unwrap().to_string()
        }
    };
    call(&b, "hive_profile", json!({ "working_on": "fees", "learned": ["the fee rule is 20"] })).await;
    let sent = call(&a, "hive_failed", json!({ "checks": [{ "name": "fee-is-15", "what_happened": "fee: expected 15, received 20" }] })).await;
    assert!(sent.starts_with("SENT.") && sent.contains("hive_profile"), "somebody without a profile is told so: {sent}");
    let heard = call(&a, "hive_messages", json!({ "wait_seconds": 5 })).await;
    assert!(heard.contains("fee-is-15") && heard.contains("the fee rule is 20"), "{heard}");
    assert_eq!(call(&a, "hive_failed", json!({ "checks": [] })).await, "Name at least one check.");
}

/// Sends bytes as they are, with a pause between the parts.
async fn raw(at: &str, parts: &[&str]) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(at.trim_start_matches("http://")).await.unwrap();
    for p in parts {
        s.write_all(p.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await
    }
    let mut out = String::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_string(&mut out)).await;
    out
}

#[tokio::test]
async fn cookies_may_come_in_several_headers() {
    let l = lab(true).await;
    let login = l.http.post(format!("{}/v1/login", l.at)).json(&json!({ "token": l.tokens["ann"] })).send().await.unwrap();
    let cookie = login.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let r = raw(&l.at, &[&format!("GET /v1/me HTTP/1.1\r\nHost: x\r\nConnection: close\r\nCookie: a=1\r\nCookie: {cookie}\r\n\r\n")]).await;
    assert!(r.starts_with("HTTP/1.1 200"), "{r}");
}

#[tokio::test]
async fn a_slow_request_does_not_bring_back_the_old_team() {
    let l = lab(true).await;
    let body = json!({ "client": "slow", "project": "p" }).to_string();
    let head = format!(
        "POST /v1/sessions HTTP/1.1\r\nHost: x\r\nConnection: close\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        l.tokens["ben"],
        body.len()
    );
    let (parts, admin) = ([head.as_str(), body.as_str()], async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        l.call("ann", Method::PATCH, "/v1/admin/people/ben", json!({ "team": "C" })).await.0
    });
    let (r, moved) = tokio::join!(raw(&l.at, &parts), admin);
    assert!(moved.is_success() && r.contains("\"team\":\"C\""), "{moved} {r}");
    assert!(l.hive.with(|s| s.overview(None, "", std::time::Instant::now()))["teams"].as_array().unwrap().iter().all(|t| t["name"] != "B"));
}

#[tokio::test]
async fn mcp_without_sessions_needs_the_project() {
    let l = lab(true).await;
    let call = |project: Option<&'static str>, tool: &'static str, input: Value| {
        let name = "io.modelcontextprotocol";
        let meta = json!({ format!("{name}/protocolVersion"): "2026-07-28", format!("{name}/clientInfo"): { "name": "t", "version": "1" }, format!("{name}/clientCapabilities"): {} });
        let mut r = l
            .http
            .post(format!("{}/mcp", l.at))
            .bearer_auth(&l.tokens["ann"])
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2026-07-28")
            .header("mcp-method", "tools/call")
            .header("mcp-name", tool)
            .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": input, "_meta": meta } }));
        if let Some(p) = project {
            r = r.header("x-hive-project", p)
        }
        async move {
            let r = r.send().await.unwrap();
            (r.status(), r.text().await.unwrap())
        }
    };
    let profile = json!({ "working_on": "fees", "learned": ["the fee rule is 20"] });
    assert!(call(None, "hive_profile", profile.clone()).await.1.contains("x-hive-project"));
    for p in ["shop", "maps", "shop"] {
        assert!(call(Some(p), "hive_profile", profile.clone()).await.1.contains("SAVED."))
    }
    assert_eq!(l.hive.with(|s| s.mine("ann"))["agents"].as_array().unwrap().len(), 2, "one agent for each project");
    assert_eq!(call(Some("shop"), "hive_ask", json!({ "text": "x ".repeat(200_000) })).await.0, StatusCode::PAYLOAD_TOO_LARGE);
}

/// A model that refuses the first requests and says how long to wait. Returns its address and how often it was asked.
async fn busy_model(refusals: usize, wait: &'static str) -> (SocketAddr, Arc<Mutex<usize>>) {
    let asked = Arc::new(Mutex::new(0));
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(move |State(asked): State<Arc<Mutex<usize>>>| async move {
                let number = {
                    let mut n = asked.lock().unwrap();
                    *n += 1;
                    *n
                };
                // Long enough for all requests of the first moment to be on their way.
                tokio::time::sleep(Duration::from_millis(100)).await;
                if number <= refusals {
                    return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", wait)], Json(json!({ "error": "slow down" })));
                }
                (StatusCode::OK, [("retry-after", "")], Json(json!({ "choices": [{ "message": { "content": "{\"fits\": {}}" } }] })))
            }),
        )
        .with_state(asked.clone());
    (listen(app).await, asked)
}

fn asks(at: SocketAddr, parallel: usize) -> llm::Client {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    llm::Client::new(Some(Llm { parallel, ..Llm::new(&format!("http://{at}/v1"), "small", "") }))
}

#[tokio::test]
async fn a_busy_model_gets_the_time_it_asks_for() {
    let (at, asked) = busy_model(3, "1").await;
    let (client, started) = (asks(at, 3), std::time::Instant::now());
    let answers = futures::future::join_all((0..9).map(|_| client.ask("s", "p", llm::Look::Quick, llm::Turn::Now, "fits"))).await;
    assert!(answers.iter().all(Result::is_ok), "{answers:?}");
    assert!(started.elapsed() >= Duration::from_secs(1), "it did not wait");
    assert_eq!(*asked.lock().unwrap(), 3 + 9, "three were refused and came back once, the other six waited");
    assert_eq!(client.usage.lock().unwrap().failed, 0);
}

#[tokio::test]
async fn a_model_that_refuses_for_long_is_left_alone() {
    let (at, asked) = busy_model(usize::MAX, "3600").await;
    let (client, started) = (asks(at, 3), std::time::Instant::now());
    let answers = futures::future::join_all((0..9).map(|_| client.ask("s", "p", llm::Look::Quick, llm::Turn::Now, "fits"))).await;
    assert!(answers.iter().all(Result::is_err));
    assert!(started.elapsed() < Duration::from_secs(5), "agents must not wait for it");
    assert_eq!(*asked.lock().unwrap(), 3, "only what was on its way already");
    let (_, text) = client.usage.lock().unwrap().last_problem.clone().unwrap();
    assert_eq!(text, "It has too many requests (status 429). Hive asks it again in 10 minutes.");
    // A new connection starts afresh, so that an admin does not have to wait.
    client.set(client.settings());
    assert!(client.ask("s", "p", llm::Look::Quick, llm::Turn::Now, "fits").await.is_err());
    assert_eq!(*asked.lock().unwrap(), 4);
}

#[tokio::test]
async fn an_admin_helps_a_slow_model_on_the_dashboard() {
    let l = lab(false).await;
    let set = async |b: Value| l.call("ann", Method::PUT, "/v1/admin/llm", b).await;
    let model = |more: Value| {
        let mut b = json!({ "url": "http://models.example/v1", "model": "m" });
        b.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        b
    };
    let shown = set(model(json!({}))).await.1;
    assert_eq!((&shown["timeout_seconds"], &shown["thinking"]), (&json!(25), &json!(true)));
    let shown = set(model(json!({ "timeout_seconds": 60, "thinking": false }))).await.1;
    assert_eq!((&shown["timeout_seconds"], &shown["thinking"]), (&json!(60), &json!(false)));
    let body = |l: &Lab| serde_json::from_str::<Value>(&std::fs::read_to_string(l.dir.path().join("llm.json")).unwrap()).unwrap()["body"].clone();
    assert_eq!(body(&l), json!({ "chat_template_kwargs": { "enable_thinking": false, "thinking": false } }));
    // Without these fields nothing changes, and thinking can be turned on again.
    assert_eq!(set(model(json!({}))).await.1["timeout_seconds"], 60);
    assert_eq!(set(model(json!({ "thinking": true }))).await.1["thinking"], true);
    assert_eq!(body(&l), Value::Null);
    for wrong in [0, 601] {
        assert_eq!(set(model(json!({ "timeout_seconds": wrong }))).await.0, StatusCode::BAD_REQUEST, "{wrong}");
    }
}

#[tokio::test]
async fn a_finished_agent_hears_what_it_could_still_keep() {
    let l = lab(true).await;
    let open = |quiet: bool| json!({ "client": if quiet { "one" } else { "two" }, "project": "shop", "kind": "test", "quiet": quiet });
    for quiet in [true, false] {
        let id = l.post("ann", "/v1/sessions", open(quiet)).await.1["session"].as_str().unwrap().to_string();
        l.post("ann", &format!("/v1/sessions/{id}/problems"), json!({ "problems": [{ "name": "logo", "text": "404" }] })).await;
        l.post("ann", &format!("/v1/sessions/{id}/tools/hive_ask"), json!({ "text": "Who knows the logo?" })).await;
        for _ in 0..200 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if l.hive.with(|s| s.session(&id).unwrap().searching == 0) {
                break;
            }
        }
        assert_eq!(l.post("ann", &format!("/v1/sessions/{id}/progress"), json!({ "steps": 2 })).await.0, StatusCode::NO_CONTENT);
        let (status, body) = l.post("ann", &format!("/v1/sessions/{id}/progress"), json!({ "steps": 2, "idle": true })).await;
        // Only checks, and only of an agent that has a helper to ask.
        assert_eq!((status, &body["unsettled"]), (StatusCode::OK, &if quiet { json!(["logo"]) } else { json!([]) }));
        l.post("ann", &format!("/v1/sessions/{id}/tools/hive_solved"), json!({ "room": "logo", "answer": "It was renamed." })).await;
        assert_eq!(l.post("ann", &format!("/v1/sessions/{id}/progress"), json!({ "steps": 2, "idle": true })).await.1["unsettled"], json!([]));
    }
}
