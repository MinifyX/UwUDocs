//! Areas (Privat, Firma, Twitch …): the person names them, each document sits in exactly one or
//! none. Documents not sorted by hand are sorted automatically: by the area's own words first, then
//! like hand-sorted documents from the same sender, then like the most similar hand-sorted text.

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

use crate::{ApiError, AppState, Session};

const AAD: &[u8] = b"areas";
pub const MAX_AREAS_BODY: usize = 64 * 1024;
const MAX_AREAS: usize = 50;
const MAX_WORDS: usize = 30;
const MAX_NAME: usize = 40;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Area {
    pub id: String,
    pub name: String,
    /// Words that put a document into this area, e.g. "twitch", a customer number.
    #[serde(default)]
    pub words: Vec<String>,
}

/// What a hand-sorted document teaches.
pub struct Example {
    pub area: String,
    pub sender: Option<String>,
    pub words: HashSet<String>,
}

pub fn fold(s: &str) -> String {
    s.to_lowercase().replace('ä', "ae").replace('ö', "oe").replace('ü', "ue").replace('ß', "ss")
}

/// Distinct words of 4+ letters from the start of the text.
pub fn words(text: &str) -> HashSet<String> {
    let head: String = text.chars().take(4000).collect();
    fold(&head)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4 && !w.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_owned)
        .collect()
}

/// Least share of common words for "this looks like that document".
const SIMILAR: f64 = 0.25;

pub fn guess(areas: &[Area], examples: &[Example], sender: Option<&str>, text: &str) -> Option<String> {
    let known = |id: &str| areas.iter().any(|a| a.id == id);
    // 1. The area's own words. Only a clear winner counts.
    let hay = fold(text);
    let mut hits: Vec<(usize, &str)> = areas
        .iter()
        .map(|a| {
            let n = a.words.iter().map(|w| fold(w.trim())).filter(|w| w.len() >= 2 && hay.contains(w.as_str())).count();
            (n, a.id.as_str())
        })
        .filter(|(n, _)| *n > 0)
        .collect();
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    match hits.as_slice() {
        [(_, id)] => return Some((*id).to_owned()),
        [(a, id), (b, _), ..] if a > b => return Some((*id).to_owned()),
        _ => {}
    }
    // 2. Same sender: where most of its hand-sorted documents are.
    if let Some(sender) = sender.map(fold).filter(|s| !s.trim().is_empty()) {
        let mut votes: HashMap<&str, usize> = HashMap::new();
        for e in examples.iter().filter(|e| e.sender.as_deref() == Some(sender.as_str()) && known(&e.area)) {
            *votes.entry(e.area.as_str()).or_default() += 1;
        }
        let mut votes: Vec<_> = votes.into_iter().collect();
        votes.sort_by_key(|v| std::cmp::Reverse(v.1));
        match votes.as_slice() {
            [(id, _)] => return Some((*id).to_owned()),
            [(id, a), (_, b), ..] if a > b => return Some((*id).to_owned()),
            _ => {}
        }
    }
    // 3. The most similar hand-sorted text.
    let mine = words(text);
    if mine.is_empty() {
        return None;
    }
    examples
        .iter()
        .filter(|e| known(&e.area) && !e.words.is_empty())
        .map(|e| {
            let common = mine.intersection(&e.words).count() as f64;
            (common / mine.union(&e.words).count() as f64, &e.area)
        })
        .filter(|(sim, _)| *sim >= SIMILAR)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id.clone())
}

pub fn load(st: &AppState, s: &Session) -> Result<Vec<Area>, ApiError> {
    let sealed: Option<Vec<u8>> =
        st.db.lock().expect("db lock").query_row("SELECT areas FROM users WHERE id = ?1", [s.user_id], |r| r.get(0))?;
    let Some(sealed) = sealed else { return Ok(Vec::new()) };
    Ok(serde_json::from_slice(&s.data_key.open(AAD, &sealed).map_err(anyhow::Error::from)?)?)
}

pub async fn list(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    Ok(Json(json!({ "areas": load(&st, &s)? })))
}

#[derive(Deserialize)]
pub struct SetAreas {
    areas: Vec<Area>,
}

fn check(areas: &[Area]) -> Result<(), ApiError> {
    let id_ok = |id: &str| (1..=36).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let len_ok = |t: &str| !t.trim().is_empty() && t.chars().count() <= MAX_NAME;
    let mut ids = HashSet::new();
    let ok = areas.len() <= MAX_AREAS
        && areas.iter().all(|a| {
            id_ok(&a.id)
                && ids.insert(a.id.as_str())
                && len_ok(&a.name)
                && a.words.len() <= MAX_WORDS
                && a.words.iter().all(|w| len_ok(w))
        });
    if ok {
        Ok(())
    } else {
        Err(ApiError::BadRequest("areas: up to 50, names and words 1 to 40 characters, unique ids"))
    }
}

/// Replaces the list; documents in a removed area become unsorted and are sorted again.
pub async fn set(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<SetAreas>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    check(&body.areas)?;
    let sealed = s.data_key.seal(AAD, &serde_json::to_vec(&body.areas)?);
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE users SET areas = ?1 WHERE id = ?2", rusqlite::params![sealed, s.user_id])?;
    crate::documents::sort_into_areas(&st, &s, None);
    Ok(Json(json!({})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(id: &str, words: &[&str]) -> Area {
        Area { id: id.into(), name: id.into(), words: words.iter().map(|w| (*w).into()).collect() }
    }

    fn example(area: &str, sender: &str, text: &str) -> Example {
        Example { area: area.into(), sender: Some(fold(sender)), words: words(text) }
    }

    #[test]
    fn own_words_win_then_sender_then_similar_text() {
        let areas = [area("privat", &[]), area("firma", &["MinifyX"]), area("twitch", &["Twitch", "Streamelements"])];
        let ex = [
            example("privat", "Stadtwerke Musterstadt", "Abschlag Strom Zählernummer"),
            example(
                "firma",
                "Muster Hosting GmbH",
                "Rechnung Server Miete Rechenzentrum Kundennummer Leistungszeitraum",
            ),
        ];
        assert_eq!(guess(&areas, &ex, None, "Auszahlung von Twitch Interactive").as_deref(), Some("twitch"));
        assert_eq!(guess(&areas, &ex, Some("Stadtwerke Musterstadt"), "Jahresabrechnung").as_deref(), Some("privat"));
        assert_eq!(
            guess(&areas, &ex, Some("Anderer Hoster"), "Rechnung Server Miete Rechenzentrum Kundennummer").as_deref(),
            Some("firma")
        );
        assert_eq!(guess(&areas, &ex, Some("Unbekannt"), "Ganz anderer Inhalt hier"), None);
        // A tie between the areas' own words decides nothing by itself.
        assert_eq!(guess(&areas, &[], None, "MinifyX streamt auf Twitch"), None);
        // Removed areas teach nothing.
        assert_eq!(guess(&areas[..1], &ex, Some("Muster Hosting GmbH"), "x"), None);
    }

    #[test]
    fn checks_the_list() {
        assert!(check(&[area("a", &["x"])]).is_ok());
        assert!(check(&[area("a", &[]), area("a", &[])]).is_err());
        assert!(check(&[area("a b", &[])]).is_err());
        assert!(check(&[Area { id: "a".into(), name: " ".into(), words: vec![] }]).is_err());
    }
}
