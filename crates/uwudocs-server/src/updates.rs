//! Updates from the web interface, for the admin.
//!
//! The container never replaces itself: it is read-only, without rights, and never gets the Docker
//! socket. It leaves one line in a directory it shares with a small helper on the server
//! (`deploy/uwudocs-host.sh`), which fetches the newest image, recreates the container and goes back
//! to the old version when the new one does not come up. Its answer is a file too, so it is still
//! there for the new container that comes out of it.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{ApiError, AppState, Session, now};

const REPO: &str = "MinifyX/UwUDocs";
const IMAGE: &str = "ghcr.io/minifyx/uwudocs-server";
/// GitHub is asked at most this often by itself, and only while an admin has UwUDocs open.
const CHECK_EVERY: i64 = 24 * 3600;
/// A job nobody picked up, or that never ended (the server was switched off meanwhile).
const WAITING_SECS: i64 = 120;
const RUNNING_SECS: i64 = 3600;
const MAX_LOG: u64 = 64 * 1024;
const MAX_ANSWER: u64 = 4 * 1024 * 1024;
const COMMITS: usize = 30;

pub struct Updates {
    /// Shared with the helper; it is there when the directory is.
    pub dir: PathBuf,
    pub api: String,
    /// What this binary was built from; set by CI, empty in a build of one's own.
    pub commit: Option<&'static str>,
    pub release: bool,
    /// Asking GitHub is allowed (UWUDOCS_UPDATE_CHECK=0 forbids it).
    pub check: bool,
    found: Mutex<Option<Found>>,
    asked: Mutex<Option<(String, i64)>>,
}

impl Default for Updates {
    fn default() -> Self {
        Updates {
            dir: "/host".into(),
            api: "https://api.github.com".into(),
            commit: option_env!("UWUDOCS_GIT_SHA").filter(|s| !s.is_empty()),
            release: option_env!("UWUDOCS_RELEASE").is_some_and(|s| !s.is_empty()),
            check: std::env::var("UWUDOCS_UPDATE_CHECK").map_or(true, |v| v != "0"),
            found: Mutex::default(),
            asked: Mutex::default(),
        }
    }
}

/// What the last look at GitHub said.
#[derive(Clone, Default, Serialize)]
struct Found {
    checked_at: i64,
    error: Option<String>,
    /// The newer release; none for a build of `main`, which only has commits.
    version: Option<String>,
    behind: u64,
    /// Newest first.
    commits: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Job {
    id: String,
    /// waiting, running, done, rolledBack or failed.
    state: String,
    /// A word from the helper saying where it is or what went wrong.
    #[serde(default)]
    reason: String,
    at: i64,
}

fn version_key(v: &str) -> Option<Vec<u64>> {
    v.trim_start_matches('v').split('.').map(|p| p.parse().ok()).collect()
}

/// The newest of these tags, when it is newer than `current`.
fn newer(tags: &[String], current: &str) -> Option<String> {
    let best = tags.iter().filter(|t| t.starts_with('v')).filter_map(|t| Some((version_key(t)?, t))).max()?;
    (best.0 > version_key(current)?).then(|| best.1.clone())
}

/// A file of the helper's, at most `max` bytes of its end.
fn tail(path: &Path, max: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(max))).ok()?;
    let mut out = Vec::new();
    f.take(max).read_to_end(&mut out).ok()?;
    Some(String::from_utf8_lossy(&out).into_owned())
}

impl Updates {
    /// The image tag this server follows: releases, or every state of `main`.
    fn channel(&self) -> &'static str {
        if self.release { "latest" } else { "edge" }
    }

    fn get(&self, path: &str) -> Result<Value, String> {
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).build();
        let res = agent
            .get(&format!("{}/repos/{REPO}/{path}", self.api))
            .set("accept", "application/vnd.github+json")
            .set("user-agent", "UwUDocs")
            .call()
            .map_err(|e| match e {
                ureq::Error::Status(code, _) => format!("GitHub antwortet mit Fehler {code}."),
                ureq::Error::Transport(_) => "GitHub ist nicht erreichbar.".to_owned(),
            })?;
        serde_json::from_reader(std::io::Read::take(res.into_reader(), MAX_ANSWER))
            .map_err(|_| "GitHub antwortet etwas Unerwartetes.".to_owned())
    }

    fn look(&self) -> Result<Found, String> {
        let (base, head) = if self.release {
            let tags = self.get("tags?per_page=100")?;
            let tags: Vec<String> =
                tags.as_array().into_iter().flatten().filter_map(|t| t["name"].as_str().map(str::to_owned)).collect();
            match newer(&tags, env!("CARGO_PKG_VERSION")) {
                Some(tag) => (concat!("v", env!("CARGO_PKG_VERSION")).to_owned(), tag),
                None => return Ok(Found::default()),
            }
        } else {
            let commit = self.commit.ok_or("Diese Version ist selbst gebaut, darum lässt sich nichts vergleichen.")?;
            (commit.to_owned(), "main".to_owned())
        };
        let diff = self.get(&format!("compare/{base}...{head}"))?;
        let title = |c: &Value| c["commit"]["message"].as_str()?.lines().next().map(str::to_owned);
        Ok(Found {
            version: self.release.then(|| head.trim_start_matches('v').to_owned()),
            behind: diff["ahead_by"].as_u64().ok_or("GitHub antwortet etwas Unerwartetes.")?,
            commits: diff["commits"].as_array().into_iter().flatten().rev().take(COMMITS).filter_map(title).collect(),
            ..Found::default()
        })
    }

    fn look_now(&self) {
        let found = self.look().unwrap_or_else(|e| Found { error: Some(e), ..Found::default() });
        *self.found.lock().expect("updates lock") = Some(Found { checked_at: now(), ..found });
    }

    /// The update asked for last: the helper's answer, or that it has not picked it up yet.
    fn job(&self) -> Option<Job> {
        let answer = tail(&self.dir.join("state"), 4096).and_then(|s| serde_json::from_str::<Job>(&s).ok());
        let asked = self.asked.lock().expect("updates lock").clone();
        let mut job = match asked {
            Some((id, at)) if answer.as_ref().is_none_or(|a| a.id != id) => {
                Job { id, state: "waiting".into(), reason: String::new(), at }
            }
            _ => answer?,
        };
        let age = now() - job.at;
        if (job.state == "waiting" && age > WAITING_SECS) || (job.state == "running" && age > RUNNING_SECS) {
            job.reason = if job.state == "waiting" { "helper" } else { "stopped" }.into();
            job.state = "failed".into();
        }
        Some(job)
    }

    fn ask(&self) -> Result<(), ApiError> {
        if !self.dir.is_dir() {
            return Err(ApiError::Conflict("Der Helfer für Updates ist auf dem Server nicht eingerichtet."));
        }
        let mut asked = self.asked.lock().expect("updates lock");
        let id = crate::random_token()[..16].to_owned();
        let tmp = self.dir.join("job.tmp");
        std::fs::write(&tmp, format!("{id} update {} {}\n", self.channel(), now()))?;
        std::fs::rename(&tmp, self.dir.join("job"))?;
        *asked = Some((id, now()));
        Ok(())
    }

    fn view(&self) -> Value {
        let job = self.job();
        let log = job.as_ref().filter(|j| j.state != "waiting").and_then(|_| tail(&self.dir.join("log"), MAX_LOG));
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "commit": self.commit.map(|c| c.get(..7).unwrap_or(c)),
            "release": self.release,
            "found": *self.found.lock().expect("updates lock"),
            "helper": self.dir.is_dir(),
            "command": format!(
                "docker run --rm --entrypoint cat {IMAGE}:{} /usr/local/share/uwudocs-host.sh | sudo bash -s install",
                self.channel()
            ),
            "job": job,
            "log": log.unwrap_or_default(),
        })
    }
}

/// The session of an admin; for anybody else there are no updates here.
fn admin(st: &AppState, headers: &HeaderMap) -> Result<std::sync::Arc<Session>, ApiError> {
    let s = st.session(headers)?;
    let admin: bool =
        st.db
            .lock()
            .expect("db lock")
            .query_row("SELECT is_admin FROM users WHERE id = ?1", [s.user_id], |r| r.get(0))?;
    if admin { Ok(s) } else { Err(ApiError::NotFound) }
}

/// Which version runs, whether there is a newer one, and how the last update went.
pub async fn get(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    admin(&st, &headers)?;
    let u = st.updates.clone();
    let old = u.found.lock().expect("updates lock").as_ref().is_none_or(|f| now() - f.checked_at > CHECK_EVERY);
    if u.check && old {
        tokio::task::spawn_blocking(move || u.look_now()).await?;
    }
    Ok(Json(st.updates.view()))
}

/// Looks at GitHub now.
pub async fn check(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    admin(&st, &headers)?;
    let u = st.updates.clone();
    tokio::task::spawn_blocking(move || u.look_now()).await?;
    Ok(Json(st.updates.view()))
}

#[derive(Deserialize)]
pub struct Run {
    password: String,
}

/// Asks the helper for the update. The password again: an open browser is not enough to replace the server.
pub async fn run(State(st): State<AppState>, headers: HeaderMap, Json(r): Json<Run>) -> Result<Json<Value>, ApiError> {
    let s = admin(&st, &headers)?;
    if !crate::accounts::confirm(&st, &headers, s.user_id, r.password).await? {
        return Ok(Json(json!({ "ok": false, "error": "Das Passwort stimmt nicht." })));
    }
    if st.updates.job().is_some_and(|j| matches!(j.state.as_str(), "waiting" | "running")) {
        return Err(ApiError::Conflict("Ein Update läuft schon."));
    }
    st.updates.ask()?;
    tracing::info!("update asked for in the web interface");
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_version_is_newer() {
        let tags: Vec<String> = ["v0.5.0", "v0.10.0", "v0.9.1", "v1-test", "mobile-9.0.0"].map(str::to_owned).into();
        assert_eq!(newer(&tags, "0.9.1").as_deref(), Some("v0.10.0"));
        assert_eq!(newer(&tags, "0.10.0"), None);
        assert_eq!(newer(&tags, "0.11.0"), None);
        assert_eq!(newer(&[], "0.1.0"), None);
    }

    #[test]
    fn a_job_is_one_line_and_its_answer_is_followed() {
        let dir = tempfile::tempdir().unwrap();
        let u = Updates { dir: dir.path().into(), ..Updates::default() };
        assert!(u.job().is_none());
        u.ask().unwrap();
        let line = std::fs::read_to_string(dir.path().join("job")).unwrap();
        let shape = regex::Regex::new(r"^[0-9a-f]{16} update (latest|edge) [0-9]{10}\n$").unwrap();
        assert!(shape.is_match(&line), "the helper takes nothing else: {line}");
        assert_eq!(u.job().unwrap().state, "waiting");

        let id = &line[..16];
        let answer = |id: &str, state: &str, at: i64| {
            let text = format!("{{\"id\":\"{id}\",\"state\":\"{state}\",\"reason\":\"\",\"at\":{at}}}\n");
            std::fs::write(dir.path().join("state"), text).unwrap();
        };
        answer("0000000000000000", "done", now());
        assert_eq!(u.job().unwrap().state, "waiting", "the answer to an earlier one");
        answer(id, "running", now());
        assert_eq!(u.job().unwrap().state, "running");
        answer(id, "running", now() - RUNNING_SECS - 1);
        assert_eq!(u.job().unwrap().state, "failed");
        answer(id, "done", now());
        // The new container knows nothing of the question, only finds the answer.
        let fresh = Updates { dir: dir.path().into(), ..Updates::default() };
        assert_eq!(fresh.job().unwrap().state, "done");
    }
}
