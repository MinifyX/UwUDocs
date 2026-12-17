//! The one door for the API: `POST /api/sealed` carries a whole HPKE-sealed request (method, path,
//! headers, body). It is opened, run against the inner API router and the reply is sealed back.
//!
//! Plaintext framing: `uwudocs_core::wire`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;

use axum::Router;
use axum::body::{Body, Bytes, HttpBody, to_bytes};
use axum::extract::State;
use axum::http::{HeaderName, HeaderValue, Method, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tower::ServiceExt;

use crate::{AppState, now};

/// How far a request's timestamp may be from the server clock; seen requests are remembered this long.
const MAX_SKEW_SECS: i64 = 300;
/// Recently seen requests, oldest first, so pruning is cheap.
#[derive(Default)]
pub struct SeenRequests {
    order: VecDeque<(i64, [u8; 32], Option<IpAddr>)>,
    set: HashSet<[u8; 32]>,
    per_client: HashMap<Option<IpAddr>, usize>,
}

const MAX_SEEN: usize = 200_000;
/// One client may hold only part of the table, so a flood from a few addresses cannot refuse everybody.
const MAX_SEEN_PER_CLIENT: usize = MAX_SEEN / 20;

pub enum Seen {
    New,
    Replay,
    Full,
}

impl SeenRequests {
    fn check(&mut self, enc: [u8; 32], t: i64, client: Option<IpAddr>) -> Seen {
        while self.order.front().is_some_and(|(at, _, _)| t - *at > 2 * MAX_SKEW_SECS) {
            let (_, old, who) = self.order.pop_front().expect("front exists");
            self.set.remove(&old);
            if let Some(n) = self.per_client.get_mut(&who) {
                *n -= 1;
                if *n == 0 {
                    self.per_client.remove(&who);
                }
            }
        }
        if self.set.contains(&enc) {
            return Seen::Replay;
        }
        if self.set.len() >= MAX_SEEN || self.per_client.get(&client).is_some_and(|n| *n >= MAX_SEEN_PER_CLIENT) {
            return Seen::Full;
        }
        *self.per_client.entry(client).or_default() += 1;
        self.set.insert(enc);
        self.order.push_back((t, enc, client));
        Seen::New
    }
}

/// Only these request headers are passed on to the API.
const PASSED_HEADERS: &[&str] = &["authorization", "content-type", "x-filename", "x-created-at", "x-intake-token"];

pub use uwudocs_core::wire::{RequestHead, ResponseHead, frame, unframe};

fn bad(msg: &'static str) -> Response {
    (StatusCode::BAD_REQUEST, msg).into_response()
}

/// Header the server sets on the inner request with the client's address; never taken from the app.
pub const CLIENT_IP_HEADER: &str = "x-uwudocs-client-ip";

/// Parses `UWUDOCS_TRUSTED_PROXY`: addresses or CIDR ranges, separated by commas or spaces.
pub fn parse_proxies(s: &str) -> anyhow::Result<Vec<(IpAddr, u8)>> {
    s.split([',', ' '])
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (ip, bits) = p.split_once('/').unwrap_or((p, ""));
            let ip: IpAddr = ip.parse().map_err(|_| anyhow::anyhow!("UWUDOCS_TRUSTED_PROXY: bad address {p:?}"))?;
            let max = if ip.is_ipv4() { 32 } else { 128 };
            let bits = if bits.is_empty() { Some(max) } else { bits.parse().ok().filter(|b| *b <= max) };
            Ok((ip, bits.ok_or_else(|| anyhow::anyhow!("UWUDOCS_TRUSTED_PROXY: bad range {p:?}"))?))
        })
        .collect()
}

fn in_range(ip: IpAddr, (net, bits): (IpAddr, u8)) -> bool {
    match (ip, net) {
        (IpAddr::V4(a), IpAddr::V4(n)) => bits == 0 || (u32::from(a) ^ u32::from(n)) >> (32 - bits) == 0,
        (IpAddr::V6(a), IpAddr::V6(n)) => bits == 0 || (u128::from(a) ^ u128::from(n)) >> (128 - bits) == 0,
        _ => false,
    }
}

/// An IPv6 client is counted by its /64: one connection usually owns the whole prefix.
fn per_network(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(a) => IpAddr::V6((u128::from(a) & !(u128::MAX >> 64)).into()),
        v4 => v4,
    }
}

/// The client's network: the peer, or for a trusted reverse proxy the last `X-Forwarded-For` entry.
fn client_ip(st: &AppState, req: &axum::extract::Request) -> Option<IpAddr> {
    let peer = req.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()?.0.ip().to_canonical();
    if st.trusted_proxies.iter().any(|r| in_range(peer, *r)) {
        // The proxy appends the address it saw; anything before it came from the client.
        let xff = req.headers().get_all("x-forwarded-for").iter().next_back()?.to_str().ok()?;
        return Some(per_network(xff.rsplit(',').next()?.trim().parse().ok()?));
    }
    Some(per_network(peer))
}

pub async fn handle(State((st, api)): State<(AppState, Router)>, req: axum::extract::Request) -> Response {
    let ip = client_ip(&st, &req);
    // The age check counts from arrival, so a slow upload is not refused as too old.
    let t = now();
    // The claimed size is checked before anything is read; the budget then grows with what arrives.
    let Some(len) = req.body().size_hint().exact() else {
        return (StatusCode::LENGTH_REQUIRED, "content-length required").into_response();
    };
    let Some(len) = usize::try_from(len).ok().filter(|l| *l <= crate::documents::MAX_UPLOAD + 64 * 1024) else {
        return (StatusCode::PAYLOAD_TOO_LARGE, "too large").into_response();
    };
    // Charged as bytes arrive, so a client that claims a size and sends nothing holds no budget.
    // Opening, the inner request and the reply each hold about one copy of the body.
    let busy = || (StatusCode::SERVICE_UNAVAILABLE, "busy, try again").into_response();
    let mut budget = Budget { st: st.clone(), ip, permit: None };
    if !budget.grow_to(64 * 3) {
        return busy();
    }
    let mut body = req.into_body();
    let (mut chunks, mut received) = (Vec::new(), 0usize);
    // A client that sends most of a body and then stalls would hold its budget for good.
    let deadline = std::time::Duration::from_secs(30 + (len >> 20) as u64);
    let read = tokio::time::timeout(deadline, async {
        while let Some(frame) = std::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_frame(cx)).await {
            let Ok(frame) = frame else { return Err(bad("cannot read request")) };
            let Ok(data) = frame.into_data() else { continue };
            received += data.len();
            if received > len {
                return Err(bad("cannot read request"));
            }
            if !budget.grow_to(u32::try_from((received / 1024 + 64) * 3).unwrap_or(u32::MAX)) {
                return Err(busy());
            }
            chunks.push(data);
        }
        Ok(())
    })
    .await;
    match read {
        Ok(Ok(())) => {}
        Ok(Err(res)) => return res,
        Err(_) => return (StatusCode::REQUEST_TIMEOUT, "request too slow").into_response(),
    }
    let wire = chunks.concat();
    drop(chunks);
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

    if head.ts.abs_diff(t) > MAX_SKEW_SECS.unsigned_abs() || head.ts < st.started_at {
        return reply(StatusCode::BAD_REQUEST, b"request too old or clock wrong").await;
    }
    let seen = st.seen_requests.lock().expect("replay lock").check(enc, t, ip);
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
    // A download is small going in but large coming out: the reply holds two copies while sealing.
    if !budget.grow_to(u32::try_from((body.len() / 1024) * 2).unwrap_or(u32::MAX)) {
        return reply(StatusCode::SERVICE_UNAVAILABLE, b"busy, try again").await;
    }
    let reply = seal_reply(reply_key.clone(), status, headers, body.into()).await;
    drop(budget);
    reply
}

/// Most of `MEMORY_BUDGET_KIB` one client network may hold: room for one largest upload (about
/// three copies), so a few clients cannot take all of it.
pub const MAX_SHARE_KIB: u32 = (crate::MEMORY_BUDGET_KIB * 3 / 8) as u32;

/// A request's part of the memory budget, also counted against its client network.
struct Budget {
    st: AppState,
    ip: Option<IpAddr>,
    permit: Option<tokio::sync::OwnedSemaphorePermit>,
}

impl Budget {
    fn held(&self) -> u32 {
        self.permit.as_ref().map_or(0, |p| p.num_permits() as u32)
    }

    /// Holds at least `need` KiB; false when the budget or the client's share is used up.
    fn grow_to(&mut self, need: u32) -> bool {
        let Some(more) = need.checked_sub(self.held()).filter(|m| *m > 0) else { return true };
        let mut shares = self.st.budget_by_client.lock().expect("budget lock");
        let share = shares.entry(self.ip).or_default();
        if share.saturating_add(more) > MAX_SHARE_KIB {
            return false;
        }
        let Ok(p) = self.st.memory_budget.clone().try_acquire_many_owned(more) else { return false };
        *share += more;
        match &mut self.permit {
            Some(held) => held.merge(p),
            None => self.permit = Some(p),
        }
        true
    }
}

impl Drop for Budget {
    fn drop(&mut self) {
        let held = self.held();
        let mut shares = self.st.budget_by_client.lock().expect("budget lock");
        if let Some(n) = shares.get_mut(&self.ip) {
            *n -= held;
            if *n == 0 {
                shares.remove(&self.ip);
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trusted_proxy_ranges() {
        let r = parse_proxies("172.16.0.0/12, 2001:db8::1").unwrap();
        assert!(in_range("172.18.0.3".parse().unwrap(), r[0]));
        assert!(!in_range("192.0.2.1".parse().unwrap(), r[0]));
        assert!(in_range("2001:db8::1".parse().unwrap(), r[1]));
        assert!(!in_range("2001:db8::2".parse().unwrap(), r[1]));
        assert!(parse_proxies("caddy").is_err() && parse_proxies("192.0.2.1/33").is_err());
        assert!(parse_proxies("").unwrap().is_empty());
    }

    #[test]
    fn ipv6_counts_per_64() {
        let a = per_network("2001:db8:1:2:aaaa::1".parse().unwrap());
        assert_eq!(a, per_network("2001:db8:1:2:bbbb::9".parse().unwrap()));
        assert_ne!(a, per_network("2001:db8:1:3::1".parse().unwrap()));
        assert_eq!(per_network("::ffff:192.0.2.1".parse().unwrap()), "192.0.2.1".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn one_client_cannot_fill_the_replay_table() {
        let mut seen = SeenRequests::default();
        let flood = Some("192.0.2.1".parse().unwrap());
        let mut enc = [0u8; 32];
        for i in 0..MAX_SEEN_PER_CLIENT as u32 {
            enc[..4].copy_from_slice(&i.to_le_bytes());
            assert!(matches!(seen.check(enc, 0, flood), Seen::New));
        }
        enc[31] = 1;
        assert!(matches!(seen.check(enc, 0, flood), Seen::Full));
        assert!(matches!(seen.check(enc, 0, Some("198.51.100.1".parse().unwrap())), Seen::New));
        // Once old enough, the flood's entries are forgotten again.
        enc[31] = 2;
        assert!(matches!(seen.check(enc, 2 * MAX_SKEW_SECS + 1, flood), Seen::New));
    }

    #[test]
    fn one_client_holds_only_its_share_of_the_budget() {
        let dir = tempfile::tempdir().unwrap();
        let st = AppState::open(dir.path()).unwrap();
        let a = Some("192.0.2.1".parse().unwrap());
        let mut first = Budget { st: st.clone(), ip: a, permit: None };
        assert!(first.grow_to(MAX_SHARE_KIB));
        let mut second = Budget { st: st.clone(), ip: a, permit: None };
        assert!(!second.grow_to(1), "the share is used up");
        assert!(Budget { st: st.clone(), ip: Some("198.51.100.1".parse().unwrap()), permit: None }.grow_to(1));
        drop(first);
        assert!(second.grow_to(1), "freed again");
        drop(second);
        assert!(st.budget_by_client.lock().unwrap().is_empty());
        assert_eq!(st.memory_budget.available_permits(), crate::MEMORY_BUDGET_KIB);
    }
}
