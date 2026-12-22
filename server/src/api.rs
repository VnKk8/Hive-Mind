//! The HTTP side: agents, the message stream, the dashboard and the admin's settings.
use crate::{
    config::Llm,
    engine::{Hive, LAST_LOOK, TOOLS},
    llm, mcp,
    people::{Person, hash, new_token, write_private},
    search::{self, Trouble},
    swarm::unix,
};
use axum::{
    Extension, Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{
        Html, IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{delete, get, patch, post},
};
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    convert::Infallible,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const DAY: Duration = Duration::from_secs(12 * 3600);

pub struct App {
    pub hive: Arc<Hive>,
    pub llm: Arc<llm::Client>,
    /// Set in the configuration: then the dashboard only shows it.
    pub llm_fixed: bool,
    pub data: PathBuf,
    pub https: bool,
    logins: Mutex<HashMap<String, (String, Instant)>>,
}

impl App {
    pub fn new(hive: Arc<Hive>, llm: Arc<llm::Client>, llm_fixed: bool, data: PathBuf, https: bool) -> Arc<Self> {
        Arc::new(Self { hive, llm, llm_fixed, data, https, logins: Mutex::default() })
    }
    fn person(&self, name: &str) -> Option<Person> {
        self.hive.people.read().unwrap().person(name).cloned()
    }
}

pub struct Fail(StatusCode, String);
impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}
fn bad(text: impl Into<String>) -> Fail {
    Fail(StatusCode::BAD_REQUEST, text.into())
}
type Answer = Result<Json<Value>, Fail>;

pub fn router(app: Arc<App>) -> Router {
    let agents = Router::new()
        .route("/v1/sessions", post(open))
        .route("/v1/sessions/{id}", delete(close))
        .route("/v1/sessions/{id}/tools/{tool}", post(tool))
        .route("/v1/sessions/{id}/problems", post(problems))
        .route("/v1/sessions/{id}/progress", post(progress))
        .route("/v1/sessions/{id}/last-look", post(last_look))
        .route("/v1/stream", get(stream))
        .route("/v1/me", get(me))
        .route("/v1/overview", get(overview))
        .route("/v1/mine", get(mine))
        .route("/v1/mine/{id}/take-back", post(take_back))
        .route("/v1/answers", get(answers))
        .route("/v1/answers/{id}", delete(remove_answer));
    let admin = Router::new()
        .route("/v1/admin/people", get(list_people).post(add_person))
        .route("/v1/admin/people/{name}", patch(change_person).delete(remove_person))
        .route("/v1/admin/people/{name}/token", post(reset_token))
        .route("/v1/admin/teams", post(add_team))
        .route("/v1/admin/teams/{name}", patch(change_team).delete(remove_team))
        .route("/v1/admin/llm", get(show_llm).put(set_llm))
        .route("/v1/admin/llm/test", post(test_llm))
        .layer(middleware::from_fn(only_admins));
    agents
        .merge(admin)
        .nest_service("/mcp", mcp::service(app.hive.clone()))
        .layer(middleware::from_fn_with_state(app.clone(), sign_in))
        .route("/v1/login", post(login))
        .route("/v1/logout", post(logout))
        .route("/healthz", get(|| async { "ok" }))
        .route(
            "/clients/opencode.js",
            get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], include_str!("../../clients/dist/opencode.js")) }),
        )
        .route("/clients/hive.mjs", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], include_str!("../../clients/dist/hive.mjs")) }))
        .route("/", get(|| async { Html(include_str!("../dashboard/index.html")) }))
        .route("/dashboard.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], include_str!("../dashboard/dashboard.js")) }))
        .route("/dashboard.css", get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], include_str!("../dashboard/dashboard.css")) }))
        .layer(DefaultBodyLimit::max(256 * 1024))
        .layer(middleware::from_fn(headers))
        .with_state(app)
}

async fn headers(request: Request, next: Next) -> Response {
    let mut r = next.run(request).await;
    let h = r.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    r
}

fn cookie(headers: &HeaderMap) -> Option<&str> {
    // Over HTTP/2 a browser may send its cookies in several headers.
    headers.get_all(header::COOKIE).iter().filter_map(|h| h.to_str().ok()).flat_map(|h| h.split(';')).find_map(|c| c.trim().strip_prefix("hive="))
}

async fn sign_in(State(app): State<Arc<App>>, mut request: Request, next: Next) -> Response {
    let bearer = request.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    let person = if let Some(token) = bearer {
        app.hive.people.read().unwrap().by_token(token.trim()).cloned()
    } else {
        // A cookie comes along by itself, so a change also needs a header that no other website can send.
        let own_page = request.method().is_safe() || request.headers().contains_key("x-hive");
        let name = cookie(request.headers())
            .filter(|_| own_page)
            .and_then(|c| app.logins.lock().unwrap().get(&hash(c)).filter(|(_, until)| *until > Instant::now()).map(|(n, _)| n.clone()));
        name.and_then(|n| app.person(&n))
    };
    match person {
        Some(p) => {
            request.extensions_mut().insert(p);
            next.run(request).await
        }
        None => Fail(StatusCode::UNAUTHORIZED, "Sign in with your personal Hive token.".into()).into_response(),
    }
}

async fn only_admins(Extension(p): Extension<Person>, request: Request, next: Next) -> Response {
    if p.admin { next.run(request).await } else { Fail(StatusCode::FORBIDDEN, "Only an admin can do this.".into()).into_response() }
}

// ---- agents

#[derive(Deserialize)]
struct Open {
    client: String,
    #[serde(default)]
    project: String,
    #[serde(default)]
    kind: String,
}

async fn open(State(app): State<Arc<App>>, Extension(p): Extension<Person>, Json(o): Json<Open>) -> Answer {
    if o.client.is_empty() || o.client.len() > 80 || o.client.starts_with("mcp:") {
        return Err(bad("client must have 1 to 80 characters."));
    }
    let opened = app.hive.with(|s| {
        let id = s.open(&p.name, &o.client, &o.project, &o.kind, Instant::now())?;
        Some((s.session(&id)?.team.clone(), id))
    });
    let (team, id) = opened.ok_or(Fail(StatusCode::UNAUTHORIZED, "You have been removed from Hive.".into()))?;
    Ok(Json(json!({ "session": id, "name": p.name, "team": team })))
}

/// Everybody only reaches their own sessions. A strange one looks like one that does not exist.
fn own(app: &App, p: &Person, id: &str) -> Result<(), Fail> {
    if !app.hive.with(|s| s.owns(&p.name, id)) {
        return Err(Fail(StatusCode::NOT_FOUND, "unknown_session".into()));
    }
    app.hive.here(id);
    Ok(())
}

async fn close(State(app): State<Arc<App>>, Extension(p): Extension<Person>, Path(id): Path<String>) -> Result<StatusCode, Fail> {
    own(&app, &p, &id)?;
    app.hive.with(|s| s.close(&id, Instant::now()));
    Ok(StatusCode::NO_CONTENT)
}

async fn tool(State(app): State<Arc<App>>, Extension(p): Extension<Person>, Path((id, tool)): Path<(String, String)>, Json(input): Json<Value>) -> Answer {
    own(&app, &p, &id)?;
    if !TOOLS.contains(&tool.as_str()) {
        return Err(Fail(StatusCode::NOT_FOUND, "unknown_tool".into()));
    }
    Ok(Json(json!({ "text": app.hive.tool(&id, &tool, &input) })))
}

#[derive(Deserialize)]
struct Problems {
    problems: Vec<Check>,
}
#[derive(Deserialize)]
struct Check {
    name: String,
    text: String,
}

async fn problems(State(app): State<Arc<App>>, Extension(p): Extension<Person>, Path(id): Path<String>, Json(b): Json<Problems>) -> Result<StatusCode, Fail> {
    own(&app, &p, &id)?;
    app.hive.failed(&id, &b.problems.into_iter().take(20).map(|c| Trouble { key: c.name, text: c.text }).collect::<Vec<_>>());
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Progress {
    steps: u64,
    #[serde(default)]
    idle: bool,
    #[serde(default)]
    seen: Vec<u64>,
}

async fn progress(State(app): State<Arc<App>>, Extension(p): Extension<Person>, Path(id): Path<String>, Json(b): Json<Progress>) -> Result<StatusCode, Fail> {
    own(&app, &p, &id)?;
    app.hive.with(|s| s.progress(&id, b.steps, b.idle, &b.seen, Instant::now()));
    Ok(StatusCode::NO_CONTENT)
}

async fn last_look(State(app): State<Arc<App>>, Extension(p): Extension<Person>, Path(id): Path<String>) -> Answer {
    own(&app, &p, &id)?;
    let (messages, waited) = app.hive.last_look(&id, LAST_LOOK).await;
    Ok(Json(json!({ "messages": messages, "waited_ms": waited.as_millis() as u64 })))
}

#[derive(Deserialize)]
struct Client {
    client: String,
}

/// Messages for all sessions of one program. Whatever is still unread comes again after a gap; the client knows the numbers it has seen.
async fn stream(
    State(app): State<Arc<App>>,
    Extension(p): Extension<Person>,
    Query(c): Query<Client>,
) -> Sse<impl futures::Stream<Item = Result<Event, Infallible>>> {
    let (connected, rx) = app.hive.connect(&p.name, &c.client);
    let old = app.hive.with(|s| s.unread_of(&p.name, &c.client));
    let all = futures::stream::iter(old).chain(tokio_stream::wrappers::ReceiverStream::new(rx)).map(move |push| {
        let _until_the_end = &connected;
        Ok(Event::default().data(serde_json::to_string(&push).expect("plain data")))
    });
    Sse::new(all).keep_alive(KeepAlive::new().interval(Duration::from_secs(20)))
}

async fn me(Extension(p): Extension<Person>) -> Json<Value> {
    Json(json!({ "name": p.name, "team": p.team, "admin": p.admin, "version": env!("CARGO_PKG_VERSION") }))
}

async fn overview(State(app): State<Arc<App>>, Extension(p): Extension<Person>) -> Json<Value> {
    let mut all = app.hive.with(|s| s.overview((!p.admin).then_some(p.team.as_str()), &p.name));
    let u = app.llm.usage.lock().unwrap();
    all["search"] = json!({
        "set": app.llm.settings().is_some(), "calls": u.calls, "tokens": u.tokens, "failed": u.failed, "usual_ms": u.usual_ms(),
        "problem": u.last_problem.as_ref().map(|(at, text)| json!({ "at": unix(*at), "text": text })),
    });
    Json(all)
}

/// Only ever the agents of the person who asks, for admins too.
async fn mine(State(app): State<Arc<App>>, Extension(p): Extension<Person>) -> Json<Value> {
    Json(app.hive.with(|s| s.mine(&p.name)))
}

#[derive(Deserialize)]
struct TakeBack {
    text: String,
}

async fn take_back(State(app): State<Arc<App>>, Extension(p): Extension<Person>, Path(id): Path<String>, Json(t): Json<TakeBack>) -> Result<StatusCode, Fail> {
    if app.hive.with(|s| s.take_back(&p.name, &id, &t.text)) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Fail(StatusCode::NOT_FOUND, "Your agent does not share this any more.".into()))
    }
}

async fn answers(State(app): State<Arc<App>>, Extension(p): Extension<Person>) -> Json<Value> {
    Json(app.hive.with(|s| s.answers((!p.admin).then_some(p.team.as_str()))))
}

async fn remove_answer(State(app): State<Arc<App>>, Extension(p): Extension<Person>, Path(id): Path<u64>) -> Result<StatusCode, Fail> {
    if app.hive.with(|s| s.remove_answer(id, (!p.admin).then_some(p.team.as_str()))) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Fail(StatusCode::NOT_FOUND, "Only the team that settled it or an admin can remove this answer.".into()))
    }
}

// ---- signing in to the dashboard

#[derive(Deserialize)]
struct Login {
    token: String,
}

fn set_cookie(app: &App, value: &str, seconds: u64) -> [(header::HeaderName, String); 1] {
    [(header::SET_COOKIE, format!("hive={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={seconds}{}", if app.https { "; Secure" } else { "" }))]
}

async fn login(State(app): State<Arc<App>>, Json(l): Json<Login>) -> Result<Response<Body>, Fail> {
    let p = app
        .hive
        .people
        .read()
        .unwrap()
        .by_token(l.token.trim())
        .cloned()
        .ok_or(Fail(StatusCode::UNAUTHORIZED, "This token is not known. Ask your admin for a new one.".into()))?;
    let secret = new_token();
    let mut logins = app.logins.lock().unwrap();
    logins.retain(|_, (_, until)| *until > Instant::now());
    logins.insert(hash(&secret), (p.name.clone(), Instant::now() + DAY));
    Ok((set_cookie(&app, &secret, DAY.as_secs()), Json(json!({ "name": p.name }))).into_response())
}

async fn logout(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Some(c) = cookie(&headers) {
        app.logins.lock().unwrap().remove(&hash(c));
    }
    (set_cookie(&app, "", 0), StatusCode::NO_CONTENT).into_response()
}

// ---- the admin

fn everybody(app: &App) -> Json<Value> {
    let p = app.hive.people.read().unwrap();
    Json(json!({
        "people": p.people().iter().map(|p| json!({ "name": p.name, "team": p.team, "admin": p.admin })).collect::<Vec<_>>(),
        "teams": p.teams().iter().map(|t| json!({ "name": t.name, "meets": t.meets })).collect::<Vec<_>>(),
    }))
}

/// Saves the change, applies it to running rooms and forgets the dashboard logins it concerns.
fn change(app: &App, f: impl FnOnce(&mut crate::people::People) -> Result<(), String>) -> Answer {
    f(&mut app.hive.people.write().unwrap()).map_err(bad)?;
    app.hive.rights_changed();
    Ok(everybody(app))
}
fn sign_out(app: &App, name: &str) {
    app.logins.lock().unwrap().retain(|_, (n, _)| n != name)
}

async fn list_people(State(app): State<Arc<App>>) -> Json<Value> {
    everybody(&app)
}

#[derive(Deserialize)]
struct NewPerson {
    name: String,
    team: String,
    #[serde(default)]
    admin: bool,
}
async fn add_person(State(app): State<Arc<App>>, Json(n): Json<NewPerson>) -> Answer {
    let token = app.hive.people.write().unwrap().add_person(&n.name, &n.team, n.admin).map_err(bad)?;
    Ok(Json(json!({ "token": token })))
}

#[derive(Deserialize)]
struct PersonChange {
    team: Option<String>,
    admin: Option<bool>,
}
async fn change_person(State(app): State<Arc<App>>, Path(name): Path<String>, Json(c): Json<PersonChange>) -> Answer {
    change(&app, |p| p.change_person(&name, c.team.as_deref(), c.admin))
}

async fn remove_person(State(app): State<Arc<App>>, Path(name): Path<String>) -> Answer {
    let r = change(&app, |p| p.remove_person(&name))?;
    sign_out(&app, &name);
    app.hive.disconnect(&name);
    Ok(r)
}

async fn reset_token(State(app): State<Arc<App>>, Path(name): Path<String>) -> Answer {
    let token = app.hive.people.write().unwrap().reset_token(&name).map_err(bad)?;
    sign_out(&app, &name);
    app.hive.disconnect(&name);
    Ok(Json(json!({ "token": token })))
}

#[derive(Deserialize)]
struct NewTeam {
    name: String,
}
async fn add_team(State(app): State<Arc<App>>, Json(n): Json<NewTeam>) -> Answer {
    change(&app, |p| p.add_team(&n.name))
}

#[derive(Deserialize)]
struct TeamChange {
    meets: Option<BTreeSet<String>>,
}
async fn change_team(State(app): State<Arc<App>>, Path(name): Path<String>, Json(c): Json<TeamChange>) -> Answer {
    change(&app, |p| p.set_meets(&name, c.meets))
}
async fn remove_team(State(app): State<Arc<App>>, Path(name): Path<String>) -> Answer {
    change(&app, |p| p.remove_team(&name))
}

async fn show_llm(State(app): State<Arc<App>>) -> Json<Value> {
    let l = app.llm.settings();
    Json(
        json!({ "fixed": app.llm_fixed, "url": l.as_ref().map(|l| &l.url), "model": l.as_ref().map(|l| &l.model), "has_key": l.as_ref().is_some_and(|l| !l.api_key.is_empty()) }),
    )
}

#[derive(Deserialize)]
struct NewLlm {
    url: String,
    model: String,
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    keep_key: bool,
}

impl NewLlm {
    /// The stored key only stays with the address it was entered for. Otherwise a new address would receive the old key.
    fn build(&self, old: Option<Llm>) -> Result<Llm, Fail> {
        let same = old.filter(|o| o.url.trim_end_matches('/') == self.url.trim().trim_end_matches('/'));
        if self.keep_key && same.is_none() {
            return Err(bad("The address has changed, so please enter the key again."));
        }
        let mut llm = same.unwrap_or_else(|| Llm::new(&self.url, &self.model, ""));
        llm.model = self.model.trim().into();
        if !self.keep_key {
            llm.api_key = self.api_key.trim().into()
        }
        llm.check().map_err(bad)?;
        Ok(llm)
    }
}

async fn set_llm(State(app): State<Arc<App>>, Json(n): Json<NewLlm>) -> Answer {
    if app.llm_fixed {
        return Err(bad("The model is set in the configuration of the server."));
    }
    let llm = n.build(app.llm.settings())?;
    write_private(&app.data.join("llm.json"), &serde_json::to_vec_pretty(&llm).expect("plain data"))
        .map_err(|e| Fail(StatusCode::INTERNAL_SERVER_ERROR, format!("Could not save: {e}")))?;
    app.llm.set(Some(llm));
    Ok(show_llm(State(app)).await)
}

async fn test_llm(State(app): State<Arc<App>>, Json(n): Json<Option<NewLlm>>) -> Answer {
    let client = match n {
        Some(n) if !app.llm_fixed => llm::Client::new(Some(n.build(app.llm.settings())?)),
        _ => llm::Client::new(app.llm.settings()),
    };
    let started = Instant::now();
    let result = search::trial(&client).await;
    Ok(Json(
        json!({ "ok": result.is_ok(), "text": result.err().unwrap_or_else(|| "The model found the right colleague in the example.".into()), "ms": started.elapsed().as_millis() as u64 }),
    ))
}
