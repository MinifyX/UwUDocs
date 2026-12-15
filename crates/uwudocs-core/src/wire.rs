//! What travels inside `POST /api/sealed`, in both directions: 4-byte big-endian length of a JSON
//! head, the head, then the body bytes. Shared by the server and the apps so they cannot drift.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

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

/// Head of a file from the intake agent. The agent frames head and file and seals both to the
/// owner's intake key, so the server reads name and content only once the owner is logged in.
#[derive(Serialize, Deserialize)]
pub struct IntakeHead {
    pub filename: String,
    pub content_type: String,
    /// Unix seconds; when the file arrived at the agent.
    pub created_at: i64,
}

pub fn frame(head: &[u8], body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(head.len()).expect("head under 4 GiB");
    [&len.to_be_bytes()[..], head, body].concat()
}

pub fn unframe(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let len = usize::try_from(u32::from_be_bytes(data.get(..4)?.try_into().ok()?)).ok()?;
    let head = data.get(4..4usize.checked_add(len)?)?;
    Some((head, &data[4 + len..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_roundtrip_and_short_input() {
        let f = frame(b"{}", b"body");
        assert_eq!(unframe(&f), Some((&b"{}"[..], &b"body"[..])));
        assert_eq!(unframe(&f[..5]), None);
        assert_eq!(unframe(&[0xff; 4]), None);
    }
}
