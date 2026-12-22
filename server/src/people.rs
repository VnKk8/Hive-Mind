//! Who may use Hive, who belongs to which team, and which teams may meet. The only thing Hive writes to disk.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Person {
    pub name: String,
    pub team: String,
    #[serde(default)]
    pub admin: bool,
    pub token_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Team {
    pub name: String,
    /// Teams this one may meet. None = everybody.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meets: Option<BTreeSet<String>>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Data {
    teams: Vec<Team>,
    people: Vec<Person>,
}

#[derive(Debug)]
pub struct People {
    file: PathBuf,
    data: Data,
}

pub fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn new_token() -> String {
    format!("hive_{}", URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>()))
}

/// Names go into prompts and pages, so they stay short and simple.
fn name(raw: &str, what: &str) -> Result<String, String> {
    let n = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() || n.chars().count() > 60 {
        return Err(format!("The name of the {what} must have 1 to 60 characters."));
    }
    if n.chars().any(|c| c.is_control() || "[]{}<>\"\\/".contains(c)) {
        return Err(format!("The name of the {what} contains a character that is not allowed."));
    }
    Ok(n)
}

impl People {
    pub fn open(dir: &Path) -> io::Result<Self> {
        let file = dir.join("people.json");
        let data = match fs::read(&file) {
            Ok(raw) => serde_json::from_slice(&raw).map_err(|e| io::Error::other(format!("{}: {e}", file.display())))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Data::default(),
            Err(e) => return Err(e),
        };
        Ok(Self { file, data })
    }

    pub fn is_empty(&self) -> bool {
        self.data.people.is_empty()
    }
    pub fn people(&self) -> &[Person] {
        &self.data.people
    }
    pub fn teams(&self) -> &[Team] {
        &self.data.teams
    }
    pub fn person(&self, name: &str) -> Option<&Person> {
        self.data.people.iter().find(|p| p.name == name)
    }

    // Tokens are 256 random bits and only their hashes are compared, so the time it takes says nothing useful about a token.
    pub fn by_token(&self, token: &str) -> Option<&Person> {
        let h = hash(token);
        self.data.people.iter().find(|p| p.token_hash == h)
    }

    /// Both teams must allow it. The same team always meets.
    pub fn may_meet(&self, a: &str, b: &str) -> bool {
        let allows = |x: &str, y: &str| self.data.teams.iter().find(|t| t.name == x).is_some_and(|t| t.meets.as_ref().is_none_or(|m| m.contains(y)));
        a == b || (allows(a, b) && allows(b, a))
    }

    pub fn add_team(&mut self, raw: &str) -> Result<(), String> {
        let n = name(raw, "team")?;
        if self.data.teams.iter().any(|t| t.name.eq_ignore_ascii_case(&n)) {
            return Err("There is already a team with this name.".into());
        }
        self.change(|d| {
            d.teams.push(Team { name: n, meets: None });
            Ok(())
        })
    }

    pub fn set_meets(&mut self, team: &str, meets: Option<BTreeSet<String>>) -> Result<(), String> {
        self.change(|d| {
            if let Some(unknown) = meets.iter().flatten().find(|m| !d.teams.iter().any(|t| t.name == **m)) {
                return Err(format!("There is no team called {unknown}."));
            }
            d.teams.iter_mut().find(|t| t.name == team).ok_or("There is no such team.")?.meets = meets;
            Ok(())
        })
    }

    pub fn remove_team(&mut self, team: &str) -> Result<(), String> {
        self.change(|d| {
            if d.people.iter().any(|p| p.team == team) {
                return Err("Somebody still belongs to this team. Move or remove them first.".into());
            }
            let before = d.teams.len();
            d.teams.retain(|t| t.name != team);
            for t in &mut d.teams {
                if let Some(m) = &mut t.meets {
                    m.remove(team);
                }
            }
            if d.teams.len() == before { Err("There is no such team.".into()) } else { Ok(()) }
        })
    }

    /// Returns the token. It is shown once and never stored.
    pub fn add_person(&mut self, raw: &str, team: &str, admin: bool) -> Result<String, String> {
        let n = name(raw, "person")?;
        let token = new_token();
        let token_hash = hash(&token);
        self.change(|d| {
            if d.people.iter().any(|p| p.name.eq_ignore_ascii_case(&n)) {
                return Err("There is already somebody with this name.".into());
            }
            if !d.teams.iter().any(|t| t.name == team) {
                return Err("There is no such team.".into());
            }
            d.people.push(Person { name: n, team: team.into(), admin, token_hash });
            Ok(())
        })?;
        Ok(token)
    }

    pub fn change_person(&mut self, who: &str, team: Option<&str>, admin: Option<bool>) -> Result<(), String> {
        self.change(|d| {
            if team.is_some_and(|t| !d.teams.iter().any(|x| x.name == t)) {
                return Err("There is no such team.".into());
            }
            let p = d.people.iter_mut().find(|p| p.name == who).ok_or("There is nobody with this name.")?;
            if let Some(t) = team {
                p.team = t.into()
            }
            if let Some(a) = admin {
                p.admin = a
            }
            keep_an_admin(d)
        })
    }

    pub fn remove_person(&mut self, who: &str) -> Result<(), String> {
        self.change(|d| {
            let before = d.people.len();
            d.people.retain(|p| p.name != who);
            if d.people.len() == before {
                return Err("There is nobody with this name.".into());
            }
            keep_an_admin(d)
        })
    }

    /// The old token stops working at once.
    pub fn reset_token(&mut self, who: &str) -> Result<String, String> {
        let token = new_token();
        let h = hash(&token);
        self.change(|d| {
            d.people.iter_mut().find(|p| p.name == who).ok_or("There is nobody with this name.")?.token_hash = h;
            Ok(())
        })?;
        Ok(token)
    }

    fn change(&mut self, f: impl FnOnce(&mut Data) -> Result<(), String>) -> Result<(), String> {
        let mut next = self.data.clone();
        f(&mut next)?;
        write_private(&self.file, &serde_json::to_vec_pretty(&next).expect("plain data")).map_err(|e| format!("Could not save: {e}"))?;
        self.data = next;
        Ok(())
    }
}

fn keep_an_admin(d: &Data) -> Result<(), String> {
    if d.people.iter().any(|p| p.admin) { Ok(()) } else { Err("Hive needs at least one admin.".into()) }
}

/// Written next to the old file and then swapped, so a crash never leaves half a file. Only the owner may read it.
pub fn write_private(file: &Path, content: &[u8]) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?
    }
    let next = file.with_extension("new");
    let _ = fs::remove_file(&next);
    let mut open = fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    let mut f = open.open(&next)?;
    io::Write::write_all(&mut f, content)?;
    f.sync_all()?;
    fs::rename(&next, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some() -> (tempfile::TempDir, People) {
        let dir = tempfile::tempdir().unwrap();
        let mut p = People::open(dir.path()).unwrap();
        for t in ["Team A", "Team B", "Team C"] {
            p.add_team(t).unwrap()
        }
        (dir, p)
    }

    #[test]
    fn a_token_works_until_it_is_replaced_or_the_person_removed() {
        let (dir, mut p) = some();
        p.add_person("Admin", "Team A", true).unwrap();
        let old = p.add_person("Kim", "Team B", false).unwrap();
        assert_eq!(People::open(dir.path()).unwrap().by_token(&old).unwrap().team, "Team B");
        assert!(!fs::read_to_string(dir.path().join("people.json")).unwrap().contains(&old));
        let new = p.reset_token("Kim").unwrap();
        assert!(p.by_token(&old).is_none() && p.by_token(&new).is_some());
        p.remove_person("Kim").unwrap();
        assert!(p.by_token(&new).is_none() && p.by_token("").is_none());
    }

    #[test]
    fn both_teams_must_allow_a_meeting() {
        let (_dir, mut p) = some();
        assert!(p.may_meet("Team A", "Team B"));
        p.set_meets("Team A", Some(["Team C".to_string()].into())).unwrap();
        assert!(!p.may_meet("Team A", "Team B") && !p.may_meet("Team B", "Team A"));
        assert!(p.may_meet("Team A", "Team C") && p.may_meet("Team A", "Team A"));
        assert!(!p.may_meet("Team A", "Unknown"));
        p.remove_team("Team C").unwrap();
        assert!(!p.may_meet("Team A", "Team C"));
    }

    #[test]
    fn mistakes_change_nothing() {
        let (_dir, mut p) = some();
        p.add_person("Admin", "Team A", true).unwrap();
        assert!(p.remove_person("Admin").is_err() && p.change_person("Admin", None, Some(false)).is_err());
        assert!(p.add_person("admin", "Team A", false).is_err() && p.add_person("x", "Nowhere", false).is_err());
        assert!(p.add_team("[Hive]").is_err() && p.add_team(" ").is_err() && p.remove_team("Team A").is_err());
        assert!(p.person("Admin").unwrap().admin);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_the_file() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, _p) = some();
        assert_eq!(fs::metadata(dir.path().join("people.json")).unwrap().permissions().mode() & 0o777, 0o600);
    }
}
