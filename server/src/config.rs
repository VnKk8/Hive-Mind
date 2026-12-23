//! Settings: a TOML file, and environment variables on top of it for containers.
use serde::Deserialize;
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    env, fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    pub server: Server,
    pub llm: Option<Llm>,
    pub knowledge: Option<Knowledge>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Server {
    pub listen: SocketAddr,
    /// Where people and settings are kept. Knowledge is only in memory.
    pub data: PathBuf,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    /// A proxy in front of Hive takes care of HTTPS.
    pub behind_proxy: bool,
    /// How long the profile of somebody who has closed the session can still help others. 0 = not at all.
    pub keep_profiles_hours: u64,
}

impl Default for Server {
    fn default() -> Self {
        Self { listen: ([127, 0, 0, 1], 7420).into(), data: "data".into(), tls_cert: None, tls_key: None, behind_proxy: false, keep_profiles_hours: 24 }
    }
}

/// The model that decides who can help whom. Any service that speaks chat completions.
#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Llm {
    pub url: String,
    pub model: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Added to every request, for example `temperature` or the switch that turns thinking off.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub body: Map<String, Value>,
    /// Added on top for the second, thorough look.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub thorough_body: Map<String, Value>,
    #[serde(default = "parallel")]
    pub parallel: usize,
    #[serde(default = "timeout")]
    pub timeout_seconds: u64,
}

const THINKING: [&str; 2] = ["enable_thinking", "thinking"];

fn parallel() -> usize {
    20
}
fn timeout() -> u64 {
    25
}

// The key must not end up in a log by accident.
impl std::fmt::Debug for Llm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Llm").field("url", &self.url).field("model", &self.model).field("has_key", &!self.api_key.is_empty()).finish_non_exhaustive()
    }
}

impl Llm {
    pub fn new(url: &str, model: &str, api_key: &str) -> Self {
        Self {
            url: url.trim().into(),
            model: model.trim().into(),
            api_key: api_key.trim().into(),
            headers: BTreeMap::new(),
            body: Map::new(),
            thorough_body: Map::new(),
            parallel: parallel(),
            timeout_seconds: timeout(),
        }
    }

    /// `https://host/v1` and the full address of the endpoint both work.
    pub fn endpoint(&self) -> String {
        let url = self.url.trim_end_matches('/');
        if url.ends_with("/chat/completions") { url.into() } else { format!("{url}/chat/completions") }
    }

    /// Long thinking makes help come too late. There is no common switch for it: these are the two names that self-hosted services use,
    /// and a model ignores the one that it does not know.
    pub fn thinks(&self) -> bool {
        !THINKING.iter().any(|k| self.body.get("chat_template_kwargs").and_then(|t| t.get(k)) == Some(&Value::Bool(false)))
    }

    pub fn set_thinking(&mut self, on: bool) {
        let mut switches = self.body.remove("chat_template_kwargs").and_then(|t| t.as_object().cloned()).unwrap_or_default();
        for k in THINKING {
            if on {
                switches.remove(k)
            } else {
                switches.insert(k.into(), false.into())
            };
        }
        if !switches.is_empty() {
            self.body.insert("chat_template_kwargs".into(), switches.into());
        }
    }

    pub fn check(&self) -> Result<(), String> {
        let url = reqwest::Url::parse(&self.url).map_err(|_| "The address of the model is not a valid URL.".to_string())?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err("The address of the model must start with http:// or https://.".into());
        }
        if self.model.is_empty() {
            return Err("The name of the model is missing.".into());
        }
        if self.timeout_seconds > 600 {
            return Err("timeout_seconds must be at most 600.".into());
        }
        if self.parallel == 0 || self.timeout_seconds == 0 {
            return Err("parallel and timeout_seconds must be at least 1.".into());
        }
        Ok(())
    }
}

/// A knowledge base that lasts: Hive asks it when something fails and saves there what was settled. See docs/KNOWLEDGE.md.
#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Knowledge {
    pub url: String,
    #[serde(default)]
    pub api_key: String,
    /// What a team is called there, if it is not simply the name in small letters: "Team A" is `team-a`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub teams: BTreeMap<String, String>,
}

impl std::fmt::Debug for Knowledge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Knowledge").field("url", &self.url).field("has_key", &!self.api_key.is_empty()).finish_non_exhaustive()
    }
}

impl Knowledge {
    /// None: the name has no letters that could become one, so somebody has to say what the team is called there.
    pub fn team(&self, name: &str) -> Option<String> {
        if let Some(there) = self.teams.get(name) {
            return Some(there.clone());
        }
        let small: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { ' ' }).collect();
        let small = small.split_whitespace().collect::<Vec<_>>().join("-");
        (!small.is_empty() && name.is_ascii()).then_some(small)
    }

    pub fn address(&self) -> &str {
        let url = self.url.trim().trim_end_matches('/');
        url.strip_suffix("/v1").unwrap_or(url)
    }

    pub fn check(&self) -> Result<(), String> {
        let url = reqwest::Url::parse(self.address()).map_err(|_| "The address of the knowledge base is not a valid URL.".to_string())?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err("The address of the knowledge base must start with http:// or https://.".into());
        }
        if self.api_key.trim().is_empty() || !self.api_key.trim().chars().all(|c| c.is_ascii_graphic()) {
            return Err("The key of the knowledge base is missing, or it contains a character that no key has.".into());
        }
        match self.teams.iter().find(|(_, there)| there.is_empty() || !there.chars().all(|c| c.is_ascii_graphic())) {
            Some((name, _)) => Err(format!("The name of {name} in the knowledge base may only have letters, digits and signs, without spaces.")),
            None => Ok(()),
        }
    }
}

/// `Team A=payments, Team B=orders`
fn pairs(text: &str) -> Result<BTreeMap<String, String>, String> {
    text.split(',')
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            let (name, there) = p
                .split_once('=')
                .ok_or(format!("HIVE_KNOWLEDGE_TEAMS has to look like this: Team A=payments, Team B=orders. This part does not: {}", p.trim()))?;
            Ok((name.trim().to_string(), there.trim().to_string()))
        })
        .collect()
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let default = Path::new("hive.toml");
        let file = path.or(default.exists().then_some(default));
        let mut config: Self = match file {
            Some(p) => toml::from_str(&fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?).map_err(|e| format!("{}: {e}", p.display()))?,
            None => Self::default(),
        };
        config.apply(|k| env::var(k).ok().filter(|v| !v.is_empty()))?;
        config.check()?;
        Ok(config)
    }

    fn apply(&mut self, var: impl Fn(&str) -> Option<String>) -> Result<(), String> {
        if let Some(v) = var("HIVE_LISTEN") {
            self.server.listen = v.parse().map_err(|_| format!("HIVE_LISTEN is not an address with a port: {v}"))?
        }
        if let Some(v) = var("HIVE_DATA") {
            self.server.data = v.into()
        }
        if let Some(v) = var("HIVE_BEHIND_PROXY") {
            self.server.behind_proxy = matches!(v.as_str(), "1" | "true" | "yes")
        }
        let (url, model, key) = (var("HIVE_LLM_URL"), var("HIVE_LLM_MODEL"), var("HIVE_LLM_API_KEY"));
        if let Some(llm) = &mut self.llm {
            if let Some(v) = url {
                llm.url = v
            }
            if let Some(v) = model {
                llm.model = v
            }
            if let Some(v) = key {
                llm.api_key = v
            }
        } else if let Some(url) = url {
            self.llm = Some(Llm::new(&url, &model.ok_or("HIVE_LLM_URL is set, but HIVE_LLM_MODEL is missing.")?, &key.unwrap_or_default()));
        }
        let (url, key, teams) = (var("HIVE_KNOWLEDGE_URL"), var("HIVE_KNOWLEDGE_API_KEY"), var("HIVE_KNOWLEDGE_TEAMS"));
        if let Some(url) = url {
            self.knowledge.get_or_insert(Knowledge { url: String::new(), api_key: String::new(), teams: BTreeMap::new() }).url = url
        } else if key.is_some() && self.knowledge.is_none() {
            return Err("HIVE_KNOWLEDGE_API_KEY is set, but HIVE_KNOWLEDGE_URL is missing.".into());
        }
        if let Some(k) = &mut self.knowledge {
            if let Some(v) = key {
                k.api_key = v
            }
            if let Some(v) = teams {
                k.teams = pairs(&v)?
            }
        }
        Ok(())
    }

    fn check(&self) -> Result<(), String> {
        let s = &self.server;
        if s.tls_cert.is_some() != s.tls_key.is_some() {
            return Err("tls_cert and tls_key belong together.".into());
        }
        self.llm.as_ref().map_or(Ok(()), Llm::check)?;
        self.knowledge.as_ref().map_or(Ok(()), Knowledge::check)
    }

    /// Only for the server itself: the other commands do not open anything.
    pub fn check_listen(&self) -> Result<(), String> {
        let s = &self.server;
        if !s.listen.ip().is_loopback() && s.tls_cert.is_none() && !s.behind_proxy {
            return Err(format!(
                "{} can be reached from other computers, so Hive needs HTTPS there: set tls_cert and tls_key, or behind_proxy = true if a proxy in front of Hive takes care of it.",
                s.listen
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_wins_over_the_file() {
        let mut c: Config = toml::from_str("[llm]\nurl = 'http://a/v1'\nmodel = 'm'\napi_key = 'file'\nbody = { temperature = 0 }").unwrap();
        c.apply(|k| (k == "HIVE_LLM_API_KEY").then(|| "env".into())).unwrap();
        let llm = c.llm.unwrap();
        assert_eq!((llm.api_key.as_str(), llm.endpoint().as_str(), llm.parallel), ("env", "http://a/v1/chat/completions", 20));
        assert!(!format!("{llm:?}").contains("env"));
    }

    #[test]
    fn open_network_needs_https() {
        let with = |s: &str| toml::from_str::<Config>(s).unwrap().check_listen();
        assert!(with("").is_ok());
        assert!(with("[server]\nlisten = '0.0.0.0:7420'").unwrap_err().contains("HTTPS"));
        assert!(with("[server]\nlisten = '0.0.0.0:7420'\nbehind_proxy = true").is_ok());
        assert!(toml::from_str::<Config>("[server]\nlissten = 'x'").is_err());
    }

    #[test]
    fn a_knowledge_base_needs_an_address_and_a_key() {
        let with = |vars: &[(&str, &str)]| {
            let mut c = Config::default();
            c.apply(|k| vars.iter().find(|v| v.0 == k).map(|v| v.1.into())).and_then(|()| c.check()).map(|()| c.knowledge)
        };
        assert!(with(&[]).unwrap().is_none());
        assert!(with(&[("HIVE_KNOWLEDGE_URL", "http://know:8100")]).unwrap_err().contains("key"));
        assert!(with(&[("HIVE_KNOWLEDGE_API_KEY", "k")]).unwrap_err().contains("HIVE_KNOWLEDGE_URL is missing"));
        assert!(with(&[("HIVE_KNOWLEDGE_URL", "know:8100"), ("HIVE_KNOWLEDGE_API_KEY", "k")]).unwrap_err().contains("http"));
        let all = [("HIVE_KNOWLEDGE_URL", "http://know:8100/v1/"), ("HIVE_KNOWLEDGE_API_KEY", "secret"), ("HIVE_KNOWLEDGE_TEAMS", "Team A=payments, Ж = zh,")];
        let k = with(&all).unwrap().unwrap();
        assert_eq!((k.address(), k.team("Team A").as_deref(), k.team("Ж").as_deref()), ("http://know:8100", Some("payments"), Some("zh")));
        assert_eq!((k.team("Web & Shop").as_deref(), k.team("Я"), k.team("Team Ж")), (Some("web-shop"), None, None));
        assert!(!format!("{k:?}").contains("secret"));
        assert!(with(&[all[0], all[1], ("HIVE_KNOWLEDGE_TEAMS", "Team A")]).unwrap_err().contains("Team A"));
        assert!(with(&[all[0], all[1], ("HIVE_KNOWLEDGE_TEAMS", "Team A=pay ments")]).unwrap_err().contains("Team A"));
    }

    #[test]
    fn full_endpoint_is_kept() {
        assert_eq!(Llm::new("https://x/v1/chat/completions/", "m", "").endpoint(), "https://x/v1/chat/completions");
        assert!(Llm::new("ftp://x", "m", "").check().is_err());
    }
}
