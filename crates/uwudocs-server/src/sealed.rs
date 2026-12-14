//! The one door for the API: `POST /api/sealed` carries a whole HPKE-sealed request (method, path,
//! headers, body). It is opened, run against the inner API router and the reply is sealed back.
//!
//! Plaintext framing in both directions: 4-byte big-endian length of a JSON head, the head, then
//! the body bytes.

use std::collections::{HashMap, HashSet, VecDeque};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::State;
use axum::http::{HeaderName, HeaderValue, Method, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tower::ServiceExt;

use crate::{AppState, now};

/// How far a request's timestamp may be from the server clock; seen requests are remembered this long.
const MAX_SKEW_SECS: i64 = 300;
/// Recently seen requests, oldest first, so pruning is cheap.
#[derive(Default)]
pub struct SeenRequests {
    order: VecDeque<(i64, [u8; 32])>,
    set: HashSet<[u8; 32]>,
}

const MAX_SEEN: usize = 200_000;

pub enum Seen {
    New,
    Replay,
    Full,
}

impl SeenRequests {
    fn check(&mut self, enc: [u8; 32], t: i64) -> Seen {
        while self.order.front().is_some_and(|(at, _)| t - *at > 2 * MAX_SKEW_SECS) {
            let (_, old) = self.order.pop_front().expect("front exists");
            self.set.remove(&old);
        }
        if self.set.contains(&enc) {
            return Seen::Replay;
        }
        if self.set.len() >= MAX_SEEN {
            return Seen::Full;
        }
        self.set.insert(enc);
        self.order.push_back((t, enc));
        Seen::New
    }
}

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

fn bad(msg: &'static str) -> Response {
    (StatusCode::BAD_REQUEST, msg).into_response()
}

/// Header the server sets on the inner request with the client's address; never taken from the app.
pub const CLIENT_IP_HEADER: &str = "x-uwudocs-client-ip";

/// The client's address: the peer, or what the trusted reverse proxy says in `X-Real-IP`.
fn client_ip(st: &AppState, req: &axum::extract::Request) -> Option<std::net::IpAddr> {
    let peer = req.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()?.0.ip();
    if st.trusted_proxy == Some(peer) {
        return req.headers().get("x-real-ip")?.to_str().ok()?.trim().parse().ok();
    }
    Some(peer)
}

pub async fn handle(State((st, api)): State<(AppState, Router)>, req: axum::extract::Request) -> Response {
    let ip = client_ip(&st, &req);
    let Ok(wire) = to_bytes(req.into_body(), crate::documents::MAX_UPLOAD + 64 * 1024).await else {
        return (StatusCode::PAYLOAD_TOO_LARGE, "too large").into_response();
    };
    // Opening, the inner request and the reply each hold about one copy of the body.
    let kib = u32::try_from((wire.len() / 1024 + 64) * 3).unwrap_or(u32::MAX);
    let Ok(_budget) = st.memory_budget.clone().try_acquire_many_owned(kib) else {
        return (StatusCode::SERVICE_UNAVAILABLE, "busy, try again").into_response();
    };
    let key = st.transport.clone();
    let Ok(Ok((plain, reply_key, enc))) = tokio::task::spawn_blocking(move || key.open_request(&wire)).await else {
        return bad("cannot open request");
    };
    // From here on every reply is sealed, errors too, so nobody in between can forge one.
    let reply_key = std::sync::Arc::new(reply_key);
    let reply =
        |status: StatusCode, body: &[u8]| seal_reply(reply_key.clone(), status.as_u16(), HashMap::new(), body.to_vec());
    let Some((head, body)) = unframe(&plain) else { return reply(StatusCode::BAD_REQUEST, b"malformed request").await };
    let Ok(head) = serde_json::from_slice::<RequestHead>(head) else {
        return reply(StatusCode::BAD_REQUEST, b"malformed request head").await;
    };

    let t = now();
    if head.ts.abs_diff(t) > MAX_SKEW_SECS.unsigned_abs() || head.ts < st.started_at {
        return reply(StatusCode::BAD_REQUEST, b"request too old or clock wrong").await;
    }
    let seen = st.seen_requests.lock().expect("replay lock").check(enc, t);
    match seen {
        Seen::New => {}
        Seen::Replay => return reply(StatusCode::BAD_REQUEST, b"replayed request").await,
        Seen::Full => return reply(StatusCode::SERVICE_UNAVAILABLE, b"busy, try again").await,
    }

    let Ok(method) = Method::from_bytes(head.method.as_bytes()) else {
        return reply(StatusCode::BAD_REQUEST, b"bad method").await;
    };
    if !head.path.starts_with("/api/") || head.path.starts_with("/api/sealed") {
        return reply(StatusCode::BAD_REQUEST, b"bad path").await;
    }
    let mut req = Request::builder().method(method).uri(&head.path);
    if let Some(ip) = ip {
        req = req.header(CLIENT_IP_HEADER, ip.to_string());
    }
    for (name, value) in &head.headers {
        let name = name.to_ascii_lowercase();
        if PASSED_HEADERS.contains(&name.as_str())
            && let (Ok(n), Ok(v)) = (HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_str(value))
        {
            req = req.header(n, v);
        }
    }
    let Ok(req) = req.body(Body::from(Bytes::copy_from_slice(body))) else {
        return reply(StatusCode::BAD_REQUEST, b"bad request").await;
    };
    drop(plain);

    let res = api.oneshot(req).await.expect("router is infallible");
    let status = res.status().as_u16();
    let headers =
        res.headers().iter().filter_map(|(n, v)| Some((n.as_str().to_owned(), v.to_str().ok()?.to_owned()))).collect();
    let Ok(body) = to_bytes(res.into_body(), crate::documents::MAX_UPLOAD + 1024 * 1024).await else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "reply failed").into_response();
    };
    seal_reply(reply_key.clone(), status, headers, body.to_vec()).await
}

async fn seal_reply(
    key: std::sync::Arc<uwudocs_crypto::transport::ResponseKey>,
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
) -> Response {
    let head = serde_json::to_vec(&ResponseHead { status, headers }).expect("serializable head");
    match tokio::task::spawn_blocking(move || key.seal(&frame(&head, &body))).await {
        Ok(sealed) => {
            ([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "no-store")], sealed)
                .into_response()
        }
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "reply failed").into_response(),
    }
}
