//! The connection to a knowledge base, if there is one. What it has to understand is in docs/KNOWLEDGE.md.
//! It is an extra: whatever goes wrong here, the agents go on as without it.
use crate::{config::Knowledge, text::clean};
use reqwest::Method;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant, SystemTime},
};

/// An agent is waiting for it.
const ASK: Duration = Duration::from_secs(5);
const SAVE: Duration = Duration::from_secs(20);
/// After a failure nobody waits for it again for this long.
const REST: Duration = Duration::from_secs(30);
const TEXT: usize = 900;
const FEW: usize = 5;
/// So many searches at the same time. When a whole test environment fails, the others wait for their turn instead of running into the time limit together.
const AT_ONCE: usize = 8;

/// Something that is known there.
#[derive(Debug, Clone)]
pub struct Entry {
    pub id: u64,
    pub text: String,
    /// The team it is from, as it is called there.
    pub team: String,
    /// Which version of the entry this is. Whoever confirms it or objects has to say so.
    pub wording: String,
    pub doubtful: bool,
    /// Why it is doubtful, as the end of a sentence.
    pub objection: Option<String>,
    pub check_again: bool,
    /// The day on which somebody saw it last.
    pub confirmed: String,
    /// Only the one who wrote it down says so.
    pub alone: bool,
    /// Not everybody may read it, only its own team and these.
    pub limited: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Proof {
    pub link: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewEntry {
    pub about: String,
    pub text: String,
    pub proof: Proof,
    /// The only teams that may read it, as they are called there. None: everybody.
    pub visible_to: Option<Vec<String>>,
    /// Entries that cannot be true any more if this one is.
    pub overrides: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// It does not answer right now. Later it may.
    Away(String),
    /// The address, the key or the name of the team is wrong. Only an admin can help.
    Denied(String),
    /// It does not take this one.
    Refused(u16, String),
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Away(t) | Self::Denied(t) | Self::Refused(_, t)) = self;
        write!(f, "{t}")
    }
}

#[derive(Default)]
pub struct Usage {
    pub asked: u64,
    pub found: u64,
    pub saved: u64,
    pub confirmed: u64,
    /// The last one per team, because one team can be unknown there while the others work. "" stands for all.
    problems: BTreeMap<String, (SystemTime, String)>,
}

impl Usage {
    pub fn problem(&self) -> Option<&(SystemTime, String)> {
        self.problems.values().max_by_key(|p| p.0)
    }
}

struct Connection {
    http: reqwest::Client,
    settings: Knowledge,
    rests_until: Mutex<Option<Instant>>,
}

pub struct Client {
    connection: RwLock<Option<Arc<Connection>>>,
    turns: tokio::sync::Semaphore,
    pub usage: Mutex<Usage>,
}

impl Client {
    pub fn new(settings: Option<Knowledge>) -> Self {
        let client = Self { connection: RwLock::new(None), turns: tokio::sync::Semaphore::new(AT_ONCE), usage: Mutex::default() };
        client.set(settings);
        client
    }

    pub fn set(&self, settings: Option<Knowledge>) {
        *self.connection.write().unwrap() = settings.map(|settings| {
            // A redirect could carry the key to another address.
            let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(3));
            Arc::new(Connection { http: http.build().expect("http client"), settings, rests_until: Mutex::default() })
        });
        self.usage.lock().unwrap().problems.clear();
    }

    pub fn settings(&self) -> Option<Knowledge> {
        self.connection.read().unwrap().as_ref().map(|c| c.settings.clone())
    }

    pub fn is_set(&self) -> bool {
        self.connection.read().unwrap().is_some()
    }

    /// Whether it makes sense to ask it now.
    pub fn is_ready(&self) -> bool {
        self.connection.read().unwrap().as_ref().is_some_and(|c| c.rests_until.lock().unwrap().is_none_or(|until| Instant::now() >= until))
    }

    /// What it is called there.
    pub fn team(&self, name: &str) -> Option<String> {
        self.settings()?.team(name)
    }

    /// What this team may know about it, the best first.
    pub async fn search(&self, team: &str, question: &str) -> Result<Vec<Entry>, Fault> {
        let _turn = self.turns.acquire().await;
        let answer = self.call(Method::POST, "/v1/search", team, Some(json!({ "question": question, "limit": FEW })), ASK).await?;
        let found: Vec<Entry> = answer["entries"].as_array().into_iter().flatten().filter(|e| e["kind"] != "question").filter_map(read).take(FEW).collect();
        let mut usage = self.usage.lock().unwrap();
        usage.asked += 1;
        usage.found += u64::from(!found.is_empty());
        Ok(found)
    }

    /// Gives back the number and the version of the entry.
    pub async fn save(&self, team: &str, new: &NewEntry) -> Result<(u64, String), Fault> {
        let mut body = json!({ "kind": "solved", "about": new.about, "text": new.text, "proof": proof(&new.proof) });
        if let Some(teams) = &new.visible_to {
            body["visible_to"] = json!(teams)
        }
        if !new.overrides.is_empty() {
            body["overrides"] = json!(new.overrides)
        }
        let answer = self.call(Method::POST, "/v1/entries", team, Some(body), SAVE).await?;
        let id = answer["id"]
            .as_u64()
            .ok_or_else(|| self.note("", Fault::Denied("The knowledge base did not say under which number it saved the answer.".into())))?;
        self.usage.lock().unwrap().saved += 1;
        Ok((id, answer["wording"].as_str().unwrap_or_default().into()))
    }

    /// Confirms an entry, or objects to it.
    pub async fn prove(&self, team: &str, id: u64, wording: &str, by: &Proof, right: bool) -> Result<(), Fault> {
        let body = json!({ "wording": wording, "proof": proof(by), "result": if right { "confirmed" } else { "contradicted" } });
        self.call(Method::POST, &format!("/v1/entries/{id}/proofs"), team, Some(body), SAVE).await?;
        self.usage.lock().unwrap().confirmed += u64::from(right);
        Ok(())
    }

    /// The version of an entry as it is now, and whether it is doubtful. None: it is gone.
    pub async fn standing(&self, team: &str, id: u64) -> Result<Option<(String, bool)>, Fault> {
        match self.call(Method::GET, &format!("/v1/entries/{id}"), team, None, ASK).await {
            Ok(e) if e["removed_at"].is_null() && e["replaced_by"].is_null() => {
                Ok(Some((e["wording"].as_str().unwrap_or_default().into(), e["state"] == "doubtful")))
            }
            Ok(_) | Err(Fault::Refused(404, _)) => Ok(None),
            Err(f) => Err(f),
        }
    }

    /// Whether the key may speak for this team. Leaves no trace there.
    pub async fn try_team(&self, team: &str) -> Result<(), Fault> {
        self.call(Method::GET, "/v1/entries?about=hive:test", team, None, ASK).await.map(|_| ())
    }

    /// Nobody asks for a team that is gone, so nothing else would end its problem.
    pub fn forget_problems_except(&self, teams: &BTreeSet<String>) {
        self.usage.lock().unwrap().problems.retain(|t, _| t.is_empty() || teams.contains(t))
    }

    fn note(&self, team: &str, fault: Fault) -> Fault {
        if !matches!(fault, Fault::Refused(..)) {
            tracing::warn!(%fault, "the knowledge base cannot be used");
            self.usage.lock().unwrap().problems.insert(team.into(), (SystemTime::now(), fault.to_string()));
        }
        fault
    }

    async fn call(&self, method: Method, path: &str, team: &str, body: Option<Value>, limit: Duration) -> Result<Value, Fault> {
        let connection = self.connection.read().unwrap().clone().ok_or(Fault::Away("There is no knowledge base.".into()))?;
        if let Some(until) = *connection.rests_until.lock().unwrap()
            && Instant::now() < until
        {
            return Err(Fault::Away("The knowledge base did not answer a moment ago. Hive tries it again soon.".into()));
        }
        let Some(there) = connection.settings.team(team) else {
            return Err(self.note(team, Fault::Denied(format!("Nobody has said what the team {team} is called in the knowledge base."))));
        };
        // Of these two only the status counts.
        let only_status = path.ends_with("/proofs") || path.starts_with("/v1/entries?");
        let away = |text: String| {
            *connection.rests_until.lock().unwrap() = Some(Instant::now() + REST);
            self.note("", Fault::Away(text))
        };
        let slow = || format!("The knowledge base took longer than {} seconds.", limit.as_secs());
        let mut request = connection
            .http
            .request(method, format!("{}{path}", connection.settings.address()))
            .timeout(limit)
            .bearer_auth(connection.settings.api_key.trim())
            .header("x-team", &there);
        if let Some(b) = &body {
            request = request.json(b)
        }
        let response = match request.send().await {
            Ok(r) => r,
            Err(e) => {
                return Err(away(if e.is_timeout() && !e.is_connect() {
                    slow()
                } else {
                    "The Hive server cannot reach the knowledge base. Is the address right, as seen from the server? A certificate of your company has to be known to the server too, see docs/KNOWLEDGE.md.".into()
                }));
            }
        };
        let status = response.status().as_u16();
        let answer = match response.bytes().await {
            Ok(b) => serde_json::from_slice::<Value>(&b).ok().filter(Value::is_object),
            Err(e) => return Err(away(if e.is_timeout() { slow() } else { "The answer of the knowledge base broke off.".into() })),
        };
        let why = answer.as_ref().and_then(|a| a["error"].as_str()).map(|t| format!(": {}", clean(t, 200))).unwrap_or_default();
        let broke = || format!("The knowledge base has a problem of its own (status {status}){why}.");
        match (status, answer) {
            (200..=299, a) if a.is_some() || only_status => {
                let mut usage = self.usage.lock().unwrap();
                usage.problems.remove("");
                usage.problems.remove(team);
                Ok(a.unwrap_or_default())
            }
            // It works, but it cannot do this one thing.
            (500, Some(a)) if a["error"].is_string() => {
                self.note(team, Fault::Away(broke()));
                Err(Fault::Refused(500, broke()))
            }
            (408 | 429 | 500.., _) => Err(away(broke())),
            (401, _) => Err(self.note("", Fault::Denied(format!("The knowledge base refused the key{why}.")))),
            (403, Some(a)) if a["error"].is_string() => {
                Err(self.note(team, Fault::Denied(format!("The knowledge base does not let Hive speak for {team}, there called {there}{why}."))))
            }
            (404, Some(a)) if a["error"].is_string() && path.starts_with("/v1/entries/") => {
                Err(Fault::Refused(404, a["error"].as_str().unwrap_or_default().into()))
            }
            (400..=499, Some(a)) if status != 404 && a["error"].is_string() => Err(Fault::Refused(status, clean(a["error"].as_str().unwrap_or_default(), 200))),
            _ => Err(self.note("", Fault::Denied(format!("There is no knowledge base at this address (status {status}).")))),
        }
    }
}

fn proof(p: &Proof) -> Value {
    let mut out = json!({ "proof": "person" });
    for (k, v) in serde_json::to_value(p).expect("plain data").as_object().expect("object") {
        out[k] = v.clone()
    }
    out
}

fn read(e: &Value) -> Option<Entry> {
    let text = |v: &Value, most| v.as_str().map(|t| clean(t, most)).unwrap_or_default();
    let words = text(&e["text"], TEXT);
    (!words.is_empty() && e["state"].as_str().is_none_or(|s| matches!(s, "valid" | "doubtful"))).then_some(())?;
    let names =
        |v: &Value| v.as_str().map_or_else(|| v.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" or "), Into::into);
    let only = e["applies_to"].as_object().into_iter().flatten().map(|(k, v)| format!("{k} {}", names(v))).collect::<Vec<_>>().join(", ");
    let words = if only.is_empty() { words } else { format!("Only for {}: {words}", clean(&only, 200)) };
    Some(Entry {
        id: e["id"].as_u64()?,
        text: words,
        team: text(&e["team"], 60),
        wording: e["wording"].as_str().unwrap_or_default().into(),
        doubtful: e["state"] == "doubtful",
        objection: match (text(&e["objection"]["quote"], 200), text(&e["objection"]["link"], 200)) {
            (q, _) if !q.is_empty() => Some(format!("somebody objects: {q}")),
            (_, l) if l.starts_with("entry:") => Some("a newer entry says something else".into()),
            (_, l) => (!l.is_empty()).then(|| format!("somebody objects, see {l}")),
        },
        check_again: e["check_again"] == true,
        confirmed: text(&e["confirmed_at"], 10),
        alone: e["proofs"].as_u64().is_some_and(|n| n < 2),
        // If it does not say who may read it, only those who found it.
        limited: (e.get("visible_to") != Some(&Value::Null))
            .then(|| e["visible_to"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(Into::into)).collect()),
    })
}
