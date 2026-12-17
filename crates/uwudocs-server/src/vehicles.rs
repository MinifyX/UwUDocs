//! The person's cars. Which documents belong to one car the web app works out from plates and
//! identification numbers (FIN) on the documents; here the person names a car and joins what the
//! documents cannot: a car that had other plates before, with no paper showing both.

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

use crate::{ApiError, AppState};

const AAD: &[u8] = b"vehicles";
pub const MAX_BODY: usize = 64 * 1024;
const MAX_VEHICLES: usize = 50;
const MAX_KEYS: usize = 20;
const MAX_NAME: usize = 40;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Vehicle {
    pub id: String,
    pub name: String,
    /// Plates ("KR-AB 123") and FINs that are this car.
    #[serde(default)]
    pub keys: Vec<String>,
}

pub async fn list(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let sealed: Option<Vec<u8>> =
        st.db
            .lock()
            .expect("db lock")
            .query_row("SELECT vehicles FROM users WHERE id = ?1", [s.user_id], |r| r.get(0))?;
    let vehicles: Vec<Vehicle> = match sealed {
        Some(b) => serde_json::from_slice(&s.data_key.open(AAD, &b).map_err(anyhow::Error::from)?)?,
        None => Vec::new(),
    };
    Ok(Json(json!({ "vehicles": vehicles })))
}

#[derive(Deserialize)]
pub struct SetVehicles {
    vehicles: Vec<Vehicle>,
}

fn check(v: &[Vehicle]) -> Result<(), ApiError> {
    let id_ok = |id: &str| (1..=36).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let len_ok = |t: &str| !t.trim().is_empty() && t.chars().count() <= MAX_NAME;
    let mut ids = HashSet::new();
    let ok = v.len() <= MAX_VEHICLES
        && v.iter().all(|x| {
            id_ok(&x.id)
                && ids.insert(x.id.as_str())
                && x.name.chars().count() <= MAX_NAME
                && x.keys.len() <= MAX_KEYS
                && x.keys.iter().all(|k| len_ok(k))
        });
    if ok { Ok(()) } else { Err(ApiError::BadRequest("vehicles: up to 50, names up to 40 characters, unique ids")) }
}

pub async fn set(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<SetVehicles>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    check(&body.vehicles)?;
    let sealed = s.data_key.seal(AAD, &serde_json::to_vec(&body.vehicles)?);
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE users SET vehicles = ?1 WHERE id = ?2", rusqlite::params![sealed, s.user_id])?;
    Ok(Json(json!({})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_the_list() {
        let v = |id: &str, keys: &[&str]| Vehicle {
            id: id.into(),
            name: String::new(),
            keys: keys.iter().map(|k| (*k).into()).collect(),
        };
        assert!(check(&[v("a", &["KR-JK 1004", "KK-LV 404"])]).is_ok());
        assert!(check(&[v("a", &[]), v("a", &[])]).is_err());
        assert!(check(&[v("a", &[" "])]).is_err());
    }
}
