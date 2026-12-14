//! The one door for the API: `POST /api/sealed` carries a whole HPKE-sealed request (method, path,
//! headers, body). It is opened, run against the inner API router and the reply is sealed back.
//!
//! Plaintext framing in both directions: 4-byte big-endian length of a JSON head, the head, then
//! the body bytes.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::State;
use axum::http::{HeaderName, HeaderValue, Method, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tower::ServiceExt;

use crate::AppState;

/// How far a request's timestamp may be from the server clock; seen requests are remembered this long.
const MAX_SKEW_SECS: i64 = 300;
/// Only these request headers are passed on to the API.
const PASSED_HEADERS: &[&str] = &["authorization", "content-type", "x-filename"];

#[derive(Serialize, Deserialize)]
pub struct RequestHead {
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    /// Unix seconds when the app sealed it.
    pub ts: i64,
}

#[derive(Serialize, Deserialize)]
pub struct ResponseHead {
    pub status: u16,
    pub headers: HashMap<String, String>,
}

pub fn frame(head: &[u8], body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(head.len()).expect("head under 4 GiB");
    [&len.to_be_bytes()[..], head, body].concat()
}

pub fn unframe(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let len = usize::try_from(u32::from_be_bytes(data.get(..4)?.try_into().ok()?)).ok()?;
    let head = data.get(4..4 + len)?;
    Some((head, &data[4 + len..]))
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn bad(msg: &'static str) -> Response {
    (StatusCode::BAD_REQUEST, msg).into_response()
}

pub async fn handle(State((st, api)): State<(AppState, Router)>, wire: Bytes) -> Response {
    let key = st.transport.clone();
    let Ok(Ok((plain, reply_key, enc))) = tokio::task::spawn_blocking(move || key.open_request(&wire)).await else {
        return bad("cannot open request");
    };
    let Some((head, body)) = unframe(&plain) else { return bad("malformed request") };
    let Ok(head) = serde_json::from_slice::<RequestHead>(head) else { return bad("malformed request head") };

    let t = now();
    if (head.ts - t).abs() > MAX_SKEW_SECS {
        return bad("request too old or clock wrong");
    }
    {
        let mut seen = st.seen_requests.lock().expect("replay lock");
        seen.retain(|_, at| t - *at <= 2 * MAX_SKEW_SECS);
        if seen.insert(enc, t).is_some() {
            return bad("replayed request");
        }
    }

    let Ok(method) = Method::from_bytes(head.method.as_bytes()) else { return bad("bad method") };
    if !head.path.starts_with("/api/") || head.path.starts_with("/api/sealed") {
        return bad("bad path");
    }
    let mut req = Request::builder().method(method).uri(&head.path);
    for (name, value) in &head.headers {
        let name = name.to_ascii_lowercase();
        if PASSED_HEADERS.contains(&name.as_str())
            && let (Ok(n), Ok(v)) = (HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_str(value))
        {
            req = req.header(n, v);
        }
    }
    let Ok(req) = req.body(Body::from(body.to_vec())) else { return bad("bad request") };

    let res = api.oneshot(req).await.expect("router is infallible");
    let status = res.status().as_u16();
    let headers =
        res.headers().iter().filter_map(|(n, v)| Some((n.as_str().to_owned(), v.to_str().ok()?.to_owned()))).collect();
    let Ok(body) = to_bytes(res.into_body(), usize::MAX).await else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "reply failed").into_response();
    };
    let head = serde_json::to_vec(&ResponseHead { status, headers }).expect("serializable head");
    let sealed = tokio::task::spawn_blocking(move || reply_key.seal(&frame(&head, &body))).await;
    match sealed {
        Ok(sealed) => {
            ([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "no-store")], sealed)
                .into_response()
        }
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "reply failed").into_response(),
    }
}
