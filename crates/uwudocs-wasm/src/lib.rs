//! The web interface's half of the sealed API: the same wire format (`uwudocs_core::wire`) and the
//! same HPKE transport (`uwudocs_crypto::transport`) as the apps, so the browser builds no crypto
//! of its own. JavaScript does the fetch and keeps the pinned server key.

use std::collections::HashMap;

use uwudocs_core::wire::{RequestHead, ResponseHead, frame, unframe};
use uwudocs_crypto::transport::{ResponseKey, seal_request};
use wasm_bindgen::prelude::*;

/// One sealed request: the bytes to POST to `/api/sealed`, and the key for its one reply.
#[wasm_bindgen]
pub struct Sealed {
    wire: Vec<u8>,
    key: ResponseKey,
}

#[wasm_bindgen]
impl Sealed {
    /// The bytes to send. Taken once.
    #[wasm_bindgen(js_name = takeWire)]
    pub fn take_wire(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.wire)
    }

    /// Opens the server's reply. Fails if it was not sealed for this request.
    pub fn open(&self, sealed: &[u8]) -> Result<Reply, JsError> {
        open_reply(&self.key, sealed).map_err(JsError::new)
    }
}

/// An opened reply.
#[wasm_bindgen]
pub struct Reply {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

#[wasm_bindgen]
impl Reply {
    #[wasm_bindgen(getter)]
    pub fn status(&self) -> u16 {
        self.status
    }

    /// A reply header by its lower-case name (e.g. `x-skipped`).
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers.get(name).cloned()
    }

    /// The body. Taken once.
    #[wasm_bindgen(js_name = takeBody)]
    pub fn take_body(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.body)
    }
}

/// Seals `method path` with `headers` (a JSON object of strings) and `body` to the server's
/// transport key (32 bytes). `ts` is the current time in Unix seconds.
#[wasm_bindgen]
pub fn seal(
    server_key: &[u8],
    method: &str,
    path: &str,
    headers: &str,
    ts: f64,
    body: &[u8],
) -> Result<Sealed, JsError> {
    seal_inner(server_key, method, path, headers, ts, body).map_err(JsError::new)
}

fn seal_inner(
    server_key: &[u8],
    method: &str,
    path: &str,
    headers: &str,
    ts: f64,
    body: &[u8],
) -> Result<Sealed, &'static str> {
    let headers: HashMap<String, String> = serde_json::from_str(headers).map_err(|_| "headers unreadable")?;
    #[allow(clippy::cast_possible_truncation)] // whole seconds, far inside i64
    let head = RequestHead { method: method.to_owned(), path: path.to_owned(), headers, ts: ts as i64 };
    let head = serde_json::to_vec(&head).map_err(|_| "head unserializable")?;
    let (wire, key) = seal_request(server_key, &frame(&head, body)).map_err(|_| "server key invalid")?;
    Ok(Sealed { wire, key })
}

fn open_reply(key: &ResponseKey, sealed: &[u8]) -> Result<Reply, &'static str> {
    let plain = key.open(sealed).map_err(|_| "reply not from the pinned server")?;
    let (head, body) = unframe(&plain).ok_or("reply damaged")?;
    let head: ResponseHead = serde_json::from_slice(head).map_err(|_| "reply damaged")?;
    Ok(Reply { status: head.status, headers: head.headers, body: body.to_vec() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use uwudocs_crypto::transport::ServerKey;

    #[test]
    fn roundtrip_against_the_server_side() {
        let server = ServerKey::generate();
        let mut sealed =
            seal_inner(&server.public_bytes(), "GET", "/api/documents", r#"{"authorization":"Bearer t"}"#, 1e9, b"")
                .unwrap();
        let (plain, reply_key, _) = server.open_request(&sealed.take_wire()).unwrap();
        let (head, body) = unframe(&plain).unwrap();
        let head: RequestHead = serde_json::from_slice(head).unwrap();
        assert_eq!((head.method.as_str(), head.path.as_str(), head.ts), ("GET", "/api/documents", 1_000_000_000));
        assert_eq!(head.headers["authorization"], "Bearer t");
        assert!(body.is_empty());

        let headers = HashMap::from([("x-skipped".to_owned(), "2".to_owned())]);
        let head = serde_json::to_vec(&ResponseHead { status: 200, headers }).unwrap();
        let mut reply = open_reply(&sealed.key, &reply_key.seal(&frame(&head, b"{}"))).unwrap();
        assert_eq!((reply.header("x-skipped"), reply.header("etag")), (Some("2".to_owned()), None));
        assert_eq!((reply.status, reply.take_body()), (200, b"{}".to_vec()));

        // Another server's reply, and junk headers, are refused.
        assert!(open_reply(&sealed.key, &ServerKey::generate().public_bytes()).is_err());
        assert!(seal_inner(&server.public_bytes(), "GET", "/", "[]", 0.0, b"").is_err());
        assert!(seal_inner(&[0; 3], "GET", "/", "{}", 0.0, b"").is_err());
    }
}
