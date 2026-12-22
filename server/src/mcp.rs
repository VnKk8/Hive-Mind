//! The same tools for every other program: Claude Code, Codex and whatever speaks MCP.
//! MCP cannot push a message into a running agent, so waiting messages come with the next answer of a tool.
use crate::{engine::Hive, people::Person, swarm::Message};
use rmcp::{ErrorData, ServerHandler, handler::server::{router::tool::ToolRouter, wrapper::Parameters}, model::{Implementation, ServerCapabilities, ServerConfig}, schemars::{self, JsonSchema}, service::RequestContext, tool, tool_handler, tool_router, transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager}, RoleServer};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{sync::Arc, time::{Duration, Instant}};

#[derive(Clone)]
pub struct Tools { hive: Arc<Hive>, #[allow(dead_code)] tool_router: ToolRouter<Self> }

#[derive(Deserialize, JsonSchema)]
struct ProfileInput {
    /// One sentence: what you test and for whom.
    working_on: String,
    /// What you know that an agent outside your task could run into: every decision, change, known bug and finding, each in one sentence. Say who or what each one covers and who else has to act on it, as your material says it, neither wider nor narrower.
    learned: Vec<String>,
}
#[derive(Deserialize, JsonSchema)]
struct AskInput {
    /// Your question, with the context a stranger needs. Max 600 characters.
    text: String,
}
#[derive(Deserialize, JsonSchema)]
struct SayInput {
    /// The room, for example r3.
    room: String,
    /// What you want to say. Tell what you checked apart from what you only read or suspect. Max 600 characters.
    text: String,
}
#[derive(Deserialize, JsonSchema)]
struct SolvedInput {
    /// The room, for example r3.
    room: String,
    /// What the answer was and why, in one or two sentences.
    answer: String,
}
#[derive(Deserialize, JsonSchema)]
struct MessagesInput {
    /// Wait up to this many seconds if help is still on the way. At most 45. Use it once before you finish.
    #[serde(default)]
    wait_seconds: u64,
}

/// The session behind a request: the MCP session if there is one, otherwise the person and the project named in the header.
fn session(hive: &Hive, context: &RequestContext<RoleServer>) -> Result<String, ErrorData> {
    let parts = context.extensions.get::<axum::http::request::Parts>().ok_or_else(|| ErrorData::internal_error("no request", None))?;
    let person = parts.extensions.get::<Person>().ok_or_else(|| ErrorData::invalid_request("not signed in", None))?;
    let header = |n: &str| parts.headers.get(n).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let project = header("x-hive-project");
    let key = Some(header("mcp-session-id")).filter(|s| !s.is_empty()).unwrap_or_else(|| project.clone());
    let client = format!("mcp:{key}");
    let now = Instant::now();
    Ok(hive.with(|s| {
        let id = s.find(&person.name, &client).unwrap_or_else(|| s.open(&person.name, &person.team, &client, if project.is_empty() { "a project" } else { &project }, "mcp", now));
        s.stepped(&id, now);
        id
    }))
}

fn show(messages: &[Message]) -> String { messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>().join("\n\n") }

impl Tools {
    fn call(&self, context: &RequestContext<RoleServer>, tool: &str, input: Value) -> Result<String, ErrorData> {
        let id = session(&self.hive, context)?;
        let text = self.hive.tool(&id, tool, &input);
        Ok([text, self.read(&id)].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n"))
    }
    fn read(&self, id: &str) -> String { show(&self.hive.with(|s| s.read_all(id, Instant::now()))) }
}

#[tool_router]
impl Tools {
    fn new(hive: Arc<Hive>) -> Self { Self { hive, tool_router: Self::tool_router() } }

    #[tool(description = "Write or replace your profile, so that others can find you. Do it as soon as you have read your material.")]
    async fn hive_profile(&self, Parameters(i): Parameters<ProfileInput>, context: RequestContext<RoleServer>) -> Result<String, ErrorData> { self.call(&context, "hive_profile", json!({ "working_on": i.working_on, "learned": i.learned })) }

    #[tool(description = "Ask everybody at once: \"hey, I have a question\". Use it when a check fails or whenever you are unsure. Hive brings in whoever may know. Returns at once; read the answers with hive_messages.")]
    async fn hive_ask(&self, Parameters(i): Parameters<AskInput>, context: RequestContext<RoleServer>) -> Result<String, ErrorData> { self.call(&context, "hive_ask", json!({ "text": i.text })) }

    #[tool(description = "Say something in a room you are in. Everybody in it reads it at their next step.")]
    async fn hive_say(&self, Parameters(i): Parameters<SayInput>, context: RequestContext<RoleServer>) -> Result<String, ErrorData> { self.call(&context, "hive_say", json!({ "room": i.room, "text": i.text })) }

    #[tool(description = "Tell a room how your problem was settled. Hive keeps the answer for the next one who runs into it.")]
    async fn hive_solved(&self, Parameters(i): Parameters<SolvedInput>, context: RequestContext<RoleServer>) -> Result<String, ErrorData> { self.call(&context, "hive_solved", json!({ "room": i.room, "answer": i.answer })) }

    #[tool(description = "Read what others have written to you. Before you finish your work, call it once with wait_seconds 45: it returns as soon as there is something, or at once if nobody is on the way.")]
    async fn hive_messages(&self, Parameters(i): Parameters<MessagesInput>, context: RequestContext<RoleServer>) -> Result<String, ErrorData> {
        let id = session(&self.hive, &context)?;
        if i.wait_seconds > 0 { self.hive.last_look(&id, Duration::from_secs(i.wait_seconds)).await; }
        let text = self.read(&id);
        Ok(if text.is_empty() { "Nothing new.".into() } else { text })
    }
}

#[tool_handler]
impl ServerHandler for Tools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("hive", env!("CARGO_PKG_VERSION")))
            .with_instructions(concat!(include_str!("../../shared/guide.md"), "\nIn this program messages cannot arrive on their own. They come with the answer of the next Hive tool, or when you call hive_messages. Hive also cannot see your failing checks here: tell it with hive_ask, with the exact expected and received values. Call hive_messages with wait_seconds 45 once before you finish."))
    }
}

pub fn service(hive: Arc<Hive>) -> StreamableHttpService<Tools, LocalSessionManager> {
    // Every request carries a personal token, so there is nothing to gain for a website that points its own name at this server.
    let config = StreamableHttpServerConfig::default().disable_allowed_hosts();
    StreamableHttpService::new(move || Ok(Tools::new(hive.clone())), LocalSessionManager::default().into(), config)
}
