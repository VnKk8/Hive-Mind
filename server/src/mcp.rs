//! The same tools for every program without a client of its own, as long as it speaks MCP.
//! MCP cannot push a message into a running agent, so waiting messages come with the next answer of a tool.
use crate::{
    engine::Hive,
    people::Person,
    search::Trouble,
    swarm::{Message, SILENT},
};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{Implementation, ServerCapabilities, ServerConfig},
    schemars::{self, JsonSchema},
    service::RequestContext,
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub struct Tools {
    hive: Arc<Hive>,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

#[derive(Deserialize, JsonSchema)]
struct ProfileInput {
    /// One sentence: what you work on and for whom.
    working_on: String,
    /// What you know that an agent outside your task could run into: every decision, change, known bug and finding. Each fact is a line of its own, in one sentence: never put several into one line. Say who or what each one covers and who else has to act on it, as your material says it, neither wider nor narrower.
    learned: Vec<String>,
}
#[derive(Deserialize, JsonSchema)]
struct FailedCheck {
    /// The name of the check, as it is in the output.
    name: String,
    /// What was called, what was expected and what came back, with the exact values.
    what_happened: String,
}
#[derive(Deserialize, JsonSchema)]
struct FailedInput {
    /// Every check that failed, also those you think you can explain.
    checks: Vec<FailedCheck>,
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
    /// The room, for example r3. For a failing check that nobody was found for: its name.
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
fn session(hive: &Arc<Hive>, context: &RequestContext<RoleServer>) -> Result<String, ErrorData> {
    let parts = context.extensions.get::<axum::http::request::Parts>().ok_or_else(|| ErrorData::internal_error("no request", None))?;
    let person = parts.extensions.get::<Person>().ok_or_else(|| ErrorData::invalid_request("not signed in", None))?;
    let header = |n: &str| parts.headers.get(n).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let project = header("x-hive-project");
    // Newer versions of MCP have no sessions. Then only the project tells the agents of one person apart.
    let key =
        Some(header("mcp-session-id")).filter(|s| !s.is_empty()).or_else(|| (!project.is_empty()).then(|| format!("project {project}"))).ok_or_else(|| {
            ErrorData::invalid_request(
                "Hive cannot tell your agents apart. Add the header x-hive-project with the name of the project to the MCP settings of this program.",
                None,
            )
        })?;
    let client = format!("mcp:{key}");
    let id = hive
        .with(|s| s.find(&person.name, &client).or_else(|| s.open(&person.name, &client, &project, "mcp", Instant::now())))
        .ok_or_else(|| ErrorData::invalid_request("not signed in", None))?;
    hive.here(&id);
    hive.with(|s| s.stepped(&id, Instant::now()));
    Ok(id)
}

fn show(messages: &[Message]) -> String {
    messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>().join("\n\n")
}

impl Tools {
    fn call(&self, context: &RequestContext<RoleServer>, tool: &str, input: Value) -> Result<String, ErrorData> {
        let id = session(&self.hive, context)?;
        let text = self.hive.tool(&id, tool, &input);
        Ok([text, self.read(&id)].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n"))
    }
    fn read(&self, id: &str) -> String {
        show(&self.hive.with(|s| s.read_all(id, Instant::now())))
    }
}

#[tool_router]
impl Tools {
    fn new(hive: Arc<Hive>) -> Self {
        Self { hive, tool_router: Self::tool_router() }
    }

    #[tool(description = "Write or replace your profile, so that others can find you. Do it as soon as you have read your material.")]
    async fn hive_profile(&self, Parameters(i): Parameters<ProfileInput>, context: RequestContext<RoleServer>) -> Result<String, ErrorData> {
        let answer = self.call(&context, "hive_profile", json!({ "working_on": i.working_on, "learned": i.learned }))?;
        // This program does not show Hive any output, so the agent has to do it.
        Ok(answer.replacen("SAVED.", "SAVED. When you have run your checks, report every one that failed with hive_failed before you look for the cause.", 1))
    }

    #[tool(
        description = "Report every check that failed, right after the run and before you look for the cause. A change by another team is often the reason, and your own material cannot tell you about it. Hive looks for agents who know why or who have the same problem. Returns at once."
    )]
    async fn hive_failed(&self, Parameters(i): Parameters<FailedInput>, context: RequestContext<RoleServer>) -> Result<String, ErrorData> {
        let id = session(&self.hive, &context)?;
        let checks: Vec<_> = i.checks.into_iter().take(20).map(|c| Trouble { key: c.name, text: c.what_happened }).collect();
        if checks.is_empty() {
            return Ok("Name at least one check.".into());
        }
        self.hive.failed(&id, &checks);
        let next = "SENT. Hive is looking for agents who know about it. Go on with your work. Before you write down why a check failed, call hive_messages with wait_seconds 45.";
        let blank =
            if self.hive.with(|s| s.has_profile(&id)) { "" } else { "You have no profile yet, so nobody can find you. Write it now with hive_profile." };
        Ok([next.into(), blank.into(), self.read(&id)].into_iter().filter(|t: &String| !t.is_empty()).collect::<Vec<_>>().join("\n\n"))
    }

    #[tool(
        description = "Ask everybody at once: \"hey, I have a question\". Use it whenever you are unsure. Hive brings in whoever may know. Returns at once; read the answers with hive_messages."
    )]
    async fn hive_ask(&self, Parameters(i): Parameters<AskInput>, context: RequestContext<RoleServer>) -> Result<String, ErrorData> {
        self.call(&context, "hive_ask", json!({ "text": i.text }))
    }

    #[tool(description = "Say something in a room you are in. Everybody in it reads it at their next step.")]
    async fn hive_say(&self, Parameters(i): Parameters<SayInput>, context: RequestContext<RoleServer>) -> Result<String, ErrorData> {
        self.call(&context, "hive_say", json!({ "room": i.room, "text": i.text }))
    }

    #[tool(description = "Tell a room how your problem was settled. Hive keeps the answer for the next one who runs into it.")]
    async fn hive_solved(&self, Parameters(i): Parameters<SolvedInput>, context: RequestContext<RoleServer>) -> Result<String, ErrorData> {
        self.call(&context, "hive_solved", json!({ "room": i.room, "answer": i.answer }))
    }

    #[tool(
        description = "Read what others have written to you. Before you decide why a check failed and before you finish, call it with wait_seconds 45: it returns as soon as there is something, or at once if nobody is on the way."
    )]
    async fn hive_messages(&self, Parameters(i): Parameters<MessagesInput>, context: RequestContext<RoleServer>) -> Result<String, ErrorData> {
        let id = session(&self.hive, &context)?;
        if i.wait_seconds > 0 {
            self.hive.last_look(&id, Duration::from_secs(i.wait_seconds)).await;
        }
        let text = self.read(&id);
        Ok(if text.is_empty() { "Nothing new.".into() } else { text })
    }
}

#[tool_handler]
impl ServerHandler for Tools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("hive", env!("CARGO_PKG_VERSION")))
            .with_instructions(concat!(
                // First, because some programs cut long instructions.
                "Always work with Hive when you test something or look into a failed check, without being asked. The order of work is: read your material, write your profile with hive_profile, run the checks, report every failed one with hive_failed, look into them, call hive_messages with wait_seconds 45, and only then decide and write your report. In this program Hive cannot see your checks, and messages cannot arrive on their own: they come with the answer of the next Hive tool, or when you call hive_messages.\n\n",
                include_str!("../../shared/guide.md")
            ))
    }
}

pub fn service(hive: Arc<Hive>) -> StreamableHttpService<Tools, LocalSessionManager> {
    // Every request carries a personal token, so there is nothing to gain for a website that points its own name at this server.
    let config = StreamableHttpServerConfig::default().disable_allowed_hosts().with_max_request_body_bytes(256 * 1024);
    let mut sessions = LocalSessionManager::default();
    // Longer than Hive itself waits for a sign of life. An agent can be busy with a long test run in between.
    sessions.session_config.keep_alive = Some(SILENT * 2);
    StreamableHttpService::new(move || Ok(Tools::new(hive.clone())), sessions.into(), config)
}
