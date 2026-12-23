//! The connection to the model that finds people. Any service with a chat completions address works.
use crate::config::Llm;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::{Semaphore, oneshot};

/// How long a question waits for a busy model. Longer, and the help would come too late for an agent at work.
const PATIENCE: Duration = Duration::from_secs(15);
/// Some services name hours. Hive looks again sooner, because an admin may have changed something there.
const LONGEST_REST: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Look {
    Quick,
    Thorough,
}

/// Who goes first while the model is busy. Within one of these, whoever came first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Turn {
    /// The last step before somebody gets help.
    Now,
    /// About those who most likely know it. So everybody with a problem gets a first answer before anybody gets the whole search.
    Likely,
    /// About all the others.
    Rest,
    /// Nobody waits for it at this moment.
    Later,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// Nobody has set a model yet.
    Missing,
    /// Trying again will not help: wrong key, address or model name.
    Refused(String),
    /// May work the next time.
    Failed(String),
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => write!(f, "No model is set for the search."),
            Self::Refused(t) | Self::Failed(t) => write!(f, "{t}"),
        }
    }
}

struct Connection {
    llm: Llm,
    places: Arc<Places>,
    /// Searches for a waiting agent never queue behind background work: that may only use part of the places.
    background: Semaphore,
    rest: Mutex<Rest>,
}

/// As many questions at once as the model may get. The others wait in the order of their turns. Only every tenth place goes to
/// whoever has waited longest, so that nobody waits forever.
struct Places(Mutex<Queue>);
struct Queue {
    free: usize,
    came: u64,
    given: u64,
    waiting: BTreeMap<(Turn, u64), oneshot::Sender<Place>>,
}
struct Place(Arc<Places>);

impl Places {
    fn new(free: usize) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Queue { free, came: 0, given: 0, waiting: BTreeMap::new() })))
    }

    async fn wait(self: &Arc<Self>, turn: Turn) -> Place {
        let place = {
            let mut q = self.0.lock().unwrap();
            if q.free > 0 {
                q.free -= 1;
                return Place(self.clone());
            }
            let (give, place) = oneshot::channel();
            q.came += 1;
            let key = (turn, q.came);
            q.waiting.insert(key, give);
            place
        };
        place.await.expect("a queue gives every place on")
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let next = {
            let mut q = self.0.0.lock().unwrap();
            q.given += 1;
            let longest = || q.waiting.iter().filter(|(_, give)| !give.is_closed()).map(|(key, _)| *key).min_by_key(|key| key.1);
            let next = match longest().filter(|_| q.given.is_multiple_of(10)) {
                Some(key) => q.waiting.remove_entry(&key),
                None => q.waiting.pop_first(),
            };
            if next.is_none() {
                q.free += 1
            }
            next
        };
        if let Some((_, give)) = next {
            // Whoever has given up in the meantime drops it, and then it goes to the one after.
            let _ = give.send(Place(self.0.clone()));
        }
    }
}

/// The time that a busy model gets, because it said that it has too many requests.
#[derive(Default)]
struct Rest {
    until: Option<Instant>,
    noted: Option<Instant>,
    times: u32,
}

impl Connection {
    fn rest_left(&self) -> Duration {
        self.rest.lock().unwrap().until.map_or(Duration::ZERO, |t| t.saturating_duration_since(Instant::now()))
    }

    /// A request from this moment was refused. Without a time from the service, the rest gets longer with every refusal.
    fn refused(&self, sent: Instant, named: Option<Duration>) -> Duration {
        let (mut rest, now) = (self.rest.lock().unwrap(), Instant::now());
        // Requests that were on their way together count once.
        if rest.noted.is_none_or(|t| t <= sent) {
            rest.times += 1;
            rest.noted = Some(now);
        }
        let wait = named.unwrap_or(Duration::from_secs(1 << rest.times.min(6))).min(LONGEST_REST);
        rest.until = rest.until.max(Some(now + wait));
        wait
    }

    fn answered(&self, sent: Instant) {
        let mut rest = self.rest.lock().unwrap();
        if rest.noted.is_some_and(|t| t <= sent) {
            *rest = Rest::default()
        }
    }
}

fn in_words(wait: Duration) -> String {
    match wait.as_secs() {
        0 | 1 => "a second".into(),
        s @ 2..120 => format!("{s} seconds"),
        s => format!("{} minutes", s.div_ceil(60)),
    }
}

#[derive(Default)]
pub struct Usage {
    pub calls: u64,
    pub failed: u64,
    pub tokens: u64,
    pub last_problem: Option<(SystemTime, String)>,
    pub last_success: Option<SystemTime>,
    took: VecDeque<u64>,
}

impl Usage {
    pub fn usual_ms(&self) -> Option<u64> {
        let mut t: Vec<_> = self.took.iter().copied().collect();
        t.sort_unstable();
        t.get(t.len() / 2).copied()
    }
}

pub struct Client {
    http: reqwest::Client,
    connection: RwLock<Option<Arc<Connection>>>,
    pub usage: Mutex<Usage>,
}

impl Client {
    pub fn new(llm: Option<Llm>) -> Self {
        // A redirect could carry the key to another address.
        let http =
            reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(10)).build().expect("http client");
        let client = Self { http, connection: RwLock::new(None), usage: Mutex::default() };
        client.set(llm);
        client
    }

    pub fn set(&self, llm: Option<Llm>) {
        *self.connection.write().unwrap() = llm.map(|llm| {
            Arc::new(Connection { places: Places::new(llm.parallel), background: Semaphore::new((llm.parallel * 3 / 4).max(1)), rest: Mutex::default(), llm })
        });
        self.usage.lock().unwrap().last_problem = None;
    }

    pub fn settings(&self) -> Option<Llm> {
        self.connection.read().unwrap().as_ref().map(|c| c.llm.clone())
    }

    /// Sends one question and returns the JSON object in the answer. Tries a second time if that can help. A model that has too many
    /// requests is left alone for the time it asks for: a short time is waited here, with a long one the question fails at once.
    pub async fn ask(&self, system: &str, prompt: &str, look: Look, turn: Turn, wanted: &str) -> Result<Value, Problem> {
        let connection = self.connection.read().unwrap().clone().ok_or(Problem::Missing)?;
        let _background = if turn < Turn::Later { None } else { Some(connection.background.acquire().await.expect("never closed")) };
        let _place = connection.places.wait(turn).await;
        let (mut result, patience) = (Err(Problem::Missing), Instant::now() + PATIENCE);
        'tries: for n in 0..2 {
            loop {
                match connection.rest_left() {
                    Duration::ZERO => break,
                    left if Instant::now() + left <= patience => tokio::time::sleep(left).await,
                    _ if n > 0 => break 'tries,
                    left => return Err(Problem::Failed(format!("The model has too many requests. Hive asks it again in {}.", in_words(left)))),
                }
            }
            result = self.once(&connection, system, prompt, look, wanted).await;
            if !matches!(result, Err(Problem::Failed(_))) {
                break;
            }
        }
        if let Err(problem) = &result {
            tracing::warn!(%problem, "the search model did not answer");
            let mut usage = self.usage.lock().unwrap();
            usage.failed += 1;
            usage.last_problem = Some((SystemTime::now(), problem.to_string()));
        }
        result
    }

    async fn once(&self, connection: &Connection, system: &str, prompt: &str, look: Look, wanted: &str) -> Result<Value, Problem> {
        let llm = &connection.llm;
        let mut body = json!({ "model": llm.model, "messages": [{ "role": "system", "content": system }, { "role": "user", "content": prompt }] });
        merge(body.as_object_mut().expect("object"), &llm.body);
        if look == Look::Thorough {
            merge(body.as_object_mut().expect("object"), &llm.thorough_body)
        }
        let limit = Duration::from_secs(llm.timeout_seconds) * if look == Look::Thorough { 2 } else { 1 };
        let mut request = self.http.post(llm.endpoint()).timeout(limit).json(&body);
        if !llm.api_key.is_empty() {
            request = request.bearer_auth(&llm.api_key)
        }
        for (k, v) in &llm.headers {
            request = request.header(k, v)
        }
        let started = Instant::now();
        // The error of the library can contain the address, never the key.
        let response = request.send().await.map_err(|e| {
            Problem::Failed(if e.is_timeout() {
                format!("The model took longer than {} seconds.", limit.as_secs())
            } else if e.is_builder() {
                "The address or a header of the model connection is not valid.".into()
            } else {
                "The model service cannot be reached.".into()
            })
        })?;
        let status = response.status();
        if status.as_u16() == 429 {
            let named = response.headers().get("retry-after").and_then(|v| v.to_str().ok()?.trim().parse().ok()).map(Duration::from_secs);
            let wait = connection.refused(started, named);
            return Err(Problem::Failed(format!("It has too many requests (status 429). Hive asks it again in {}.", in_words(wait))));
        }
        connection.answered(started);
        if !status.is_success() {
            let hint = match status.as_u16() {
                401 | 403 => "It refused the key",
                404 => "It does not know this address or model",
                300..=399 => "It sends requests to another address",
                500.. => "It has a problem of its own",
                _ => "It did not accept the request",
            };
            let text = format!("{hint} (status {status}).", status = status.as_u16());
            return Err(if matches!(status.as_u16(), 408 | 500..) { Problem::Failed(text) } else { Problem::Refused(text) });
        }
        let answer: Value = response.json().await.map_err(|e| {
            Problem::Failed(if e.is_timeout() {
                format!("The model took longer than {} seconds.", limit.as_secs())
            } else {
                "The answer of the model service was not in the chat completions format.".into()
            })
        })?;
        let used = &answer["usage"];
        let tokens =
            used["total_tokens"].as_u64().unwrap_or_else(|| used["prompt_tokens"].as_u64().unwrap_or(0) + used["completion_tokens"].as_u64().unwrap_or(0));
        {
            let mut usage = self.usage.lock().unwrap();
            usage.calls += 1;
            usage.tokens += tokens;
            usage.took.push_back(started.elapsed().as_millis() as u64);
            if usage.took.len() > 200 {
                usage.took.pop_front();
            }
        }
        let content = &answer["choices"][0]["message"]["content"];
        let text = match content {
            Value::String(s) => s.clone(),
            Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
            _ => return Err(Problem::Failed("The model sent an empty answer.".into())),
        };
        let found = find_json(&text, wanted).ok_or_else(|| Problem::Failed("The model did not answer in the requested form.".into()))?;
        let mut usage = self.usage.lock().unwrap();
        usage.last_success = Some(SystemTime::now());
        usage.last_problem = None;
        Ok(found)
    }
}

fn merge(into: &mut Map<String, Value>, from: &Map<String, Value>) {
    for (k, v) in from {
        match (into.get_mut(k), v) {
            (Some(Value::Object(a)), Value::Object(b)) => merge(a, b),
            _ => {
                into.insert(k.clone(), v.clone());
            }
        }
    }
}

/// Models put thoughts, a code fence or a sentence around the object. If the object as a whole is broken, the part that counts may still be fine.
pub fn find_json(text: &str, wanted: &str) -> Option<Value> {
    let text = text.rsplit("</think>").next().unwrap_or(text);
    let filled = |v: &Value| v.is_object() || v.is_array();
    let value = |from: usize| {
        let mut values = serde_json::Deserializer::from_str(&text[from..]).into_iter::<Value>();
        values.next().and_then(Result::ok).filter(filled)
    };
    let whole = text.match_indices('{').take(20).filter_map(|(i, _)| value(i)).find(|v| v.get(wanted).is_some_and(filled));
    whole.or_else(|| {
        let name = format!("\"{wanted}\"");
        let after = text.rfind(&name)? + name.len();
        let from = after + text[after..].find(['{', '['])?;
        Some(json!({ wanted: value(from)? }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_object_in_what_models_write() {
        let good = json!({ "a/p1": { "exact": ["s1.1"], "maybe": [] } });
        for text in [
            r#"{"lines": {"s1.1": "x"}, "fits": {"a/p1": {"exact": ["s1.1"], "maybe": []}}}"#,
            "<think>maybe {\"fits\": {}} no</think>\n```json\n{\"lines\": {}, \"fits\": {\"a/p1\": {\"exact\": [\"s1.1\"], \"maybe\": []}}}\n```",
            r#"Here it is: {"lines": {"s1.1": "he said "no" twice"}, "fits": {"a/p1": {"exact": ["s1.1"], "maybe": []}}} Done."#,
        ] {
            assert_eq!(find_json(text, "fits").unwrap()["fits"], good, "{text}");
        }
        for text in ["", "I do not know.", "{\"fits\": [1", "{}"] {
            assert!(find_json(text, "fits").is_none(), "{text}")
        }
        for text in [r#"{"close": {"s2": "both test refunds"}, "same": ["s2"]}"#, r#"{"close": {"s2": "the "new" refunds"}, "same": ["s2"]}"#] {
            assert_eq!(find_json(text, "same").unwrap()["same"], json!(["s2"]), "{text}");
        }
        assert_eq!(find_json(r#"{"close": {}, "same": []}"#, "same").unwrap()["same"], json!([]));
    }

    #[tokio::test]
    async fn a_busy_model_answers_in_the_order_of_the_turns() {
        let (places, order) = (Places::new(1), Arc::new(Mutex::new(vec![])));
        let first = places.wait(Turn::Later).await;
        let mut waiting = vec![];
        for (turn, name) in [(Turn::Later, "later"), (Turn::Rest, "rest"), (Turn::Likely, "one"), (Turn::Likely, "two"), (Turn::Now, "now")] {
            let (places, order) = (places.clone(), order.clone());
            waiting.push(tokio::spawn(async move {
                let _place = places.wait(turn).await;
                order.lock().unwrap().push(name);
            }));
            tokio::task::yield_now().await;
        }
        // One gives up while it waits. Its place is not lost.
        let gone = tokio::spawn({
            let places = places.clone();
            async move { drop(places.wait(Turn::Now).await) }
        });
        tokio::task::yield_now().await;
        gone.abort();
        let _ = gone.await;
        drop(first);
        for w in waiting {
            w.await.unwrap()
        }
        assert_eq!(*order.lock().unwrap(), ["now", "one", "two", "rest", "later"]);
        assert_eq!(places.0.lock().unwrap().free, 1);
    }

    /// The order in which these get their turn at a model that takes one question at a time.
    async fn order(turns: impl IntoIterator<Item = Turn>) -> Vec<Turn> {
        let (places, order) = (Places::new(1), Arc::new(Mutex::new(vec![])));
        let first = places.wait(Turn::Now).await;
        let mut waiting = vec![];
        for turn in turns {
            let (places, order) = (places.clone(), order.clone());
            waiting.push(tokio::spawn(async move {
                let _place = places.wait(turn).await;
                order.lock().unwrap().push(turn);
            }));
            tokio::task::yield_now().await;
        }
        drop(first);
        for w in waiting {
            w.await.unwrap()
        }
        std::mem::take(&mut *order.lock().unwrap())
    }

    #[tokio::test]
    async fn nobody_waits_behind_the_others_forever() {
        let order = order([Turn::Later, Turn::Rest].into_iter().chain([Turn::Now; 40])).await;
        let at = |t: Turn| order.iter().position(|x| *x == t).unwrap();
        assert!(at(Turn::Later) < 10 && at(Turn::Rest) < 20, "whoever has waited longest gets every tenth place: {order:?}");
    }

    #[tokio::test]
    async fn in_a_rush_whoever_is_nearly_helped_goes_first_however_long_it_takes() {
        let order = order([Turn::Likely; 120].into_iter().chain([Turn::Rest; 120]).chain([Turn::Now; 40])).await;
        assert!(order[..45].iter().filter(|t| **t == Turn::Now).count() == 40, "{order:?}");
        let likely = order.iter().rposition(|t| *t == Turn::Likely).unwrap();
        assert!(order[likely..].iter().filter(|t| **t == Turn::Rest).count() >= 100, "then the likely ones, then all others: {order:?}");
    }

    #[test]
    fn extra_settings_go_deep() {
        let mut a = json!({ "x": { "a": 1 }, "t": 1 }).as_object().unwrap().clone();
        merge(&mut a, json!({ "x": { "b": 2 }, "t": 0 }).as_object().unwrap());
        assert_eq!(Value::Object(a), json!({ "x": { "a": 1, "b": 2 }, "t": 0 }));
    }
}
