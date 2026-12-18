//! The intake agent's way in: sealed to the owner's key, taken in at login or at once.

use std::time::{Duration, Instant};

use uwudocs_core::wire::IntakeHead;
use uwudocs_core::{Client, Error};

use crate::client::{PW, serve};

fn head(name: &str) -> IntakeHead {
    IntakeHead {
        filename: name.into(),
        content_type: "application/pdf".into(),
        created_at: 1_700_000_000,
        source: None,
    }
}

fn wait_for(c: &Client, n: usize) -> Vec<uwudocs_core::Document> {
    let start = Instant::now();
    loop {
        let docs = c.documents().unwrap();
        if docs.len() >= n || start.elapsed() > Duration::from_secs(10) {
            return docs;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn agent_files_arrive_sealed_and_are_taken_in() {
    let (url, code, dir) = serve();
    let c = Client::connect(&url, None).unwrap();
    c.setup("mini", PW, &code).unwrap();
    c.login("mini", PW).unwrap();
    assert_eq!(c.agents().unwrap(), 0);
    let (token, key) = c.pair_agent().unwrap();
    assert_eq!(c.agents().unwrap(), 1);
    c.logout().unwrap();

    let agent = Client::connect(&url, Some(&c.server_key())).unwrap();
    agent.send_to_inbox(&token, &key, &head("Scan Brief.pdf"), b"%PDF-1.7 geheim").unwrap();
    assert_eq!(agent.send_to_inbox("falsch", &key, &head("x.pdf"), b"x").err(), Some(Error::Unauthorized));
    // Waiting on disk only as sealed bytes.
    let waiting: Vec<_> = std::fs::read_dir(dir.path().join("inbox")).unwrap().collect();
    assert_eq!(waiting.len(), 1);
    let raw = std::fs::read(waiting[0].as_ref().unwrap().path()).unwrap();
    assert!(!raw.windows(6).any(|w| w == b"geheim") && !raw.windows(5).any(|w| w == b"Brief"));

    // Taken in at login, with its name and date.
    c.login("mini", PW).unwrap();
    let docs = wait_for(&c, 1);
    assert_eq!((docs[0].filename.as_str(), docs[0].created_at), ("Scan Brief.pdf", 1_700_000_000));
    assert_eq!(&**c.download(&docs[0].id).unwrap(), b"%PDF-1.7 geheim");

    // While logged in it arrives at once; a second pairing keeps the same key.
    let (token2, key2) = c.pair_agent().unwrap();
    assert_eq!(key, key2);
    let from_mail = IntakeHead { source: Some("uwumail:M1/B2".into()), ..head("Zweiter.pdf") };
    agent.send_to_inbox(&token2, &key2, &from_mail, b"%PDF-1.7 zwei").unwrap();
    let docs = wait_for(&c, 2);
    assert_eq!(docs.len(), 2);
    let sources: Vec<_> = docs.iter().map(|d| (d.filename.as_str(), d.source.as_deref())).collect();
    assert!(sources.contains(&("Zweiter.pdf", Some("uwumail:M1/B2"))) && sources.contains(&("Scan Brief.pdf", None)));
    assert_eq!(std::fs::read_dir(dir.path().join("inbox")).unwrap().count(), 0);

    c.revoke_agents().unwrap();
    assert_eq!(c.agents().unwrap(), 0);
    assert_eq!(agent.send_to_inbox(&token, &key, &head("x.pdf"), b"x").err(), Some(Error::Unauthorized));
}

#[test]
fn a_lost_or_odd_agent_file_does_not_block_the_others() {
    let (url, code, dir) = serve();
    let c = Client::connect(&url, None).unwrap();
    c.setup("mini", PW, &code).unwrap();
    c.login("mini", PW).unwrap();
    let (token, key) = c.pair_agent().unwrap();
    c.logout().unwrap();

    let agent = Client::connect(&url, Some(&c.server_key())).unwrap();
    agent.send_to_inbox(&token, &key, &head("Weg.pdf"), b"%PDF-1.7 weg").unwrap();
    let lost = std::fs::read_dir(dir.path().join("inbox")).unwrap().next().unwrap().unwrap().path();
    std::fs::remove_file(lost).unwrap();
    let odd = IntakeHead {
        content_type: "text/plain\r\nX-Evil: 1".into(),
        source: Some("uwumail:\n".into()),
        ..head("Brief.txt")
    };
    agent.send_to_inbox(&token, &key, &odd, b"Hallo").unwrap();

    c.login("mini", PW).unwrap();
    let docs = wait_for(&c, 1);
    assert_eq!((docs[0].filename.as_str(), docs[0].content_type.as_str()), ("Brief.txt", "application/octet-stream"));
    assert_eq!(docs[0].source, None);
    assert_eq!(&**c.download(&docs[0].id).unwrap(), b"Hallo");
    assert_eq!(std::fs::read_dir(dir.path().join("inbox")).unwrap().count(), 0);
}
