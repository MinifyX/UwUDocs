//! The intake agent's way in: sealed to the owner's key, taken in at once with the key the server
//! holds, or at the next login for an account from before.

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

fn db(dir: &tempfile::TempDir) -> rusqlite::Connection {
    rusqlite::Connection::open(dir.path().join("uwudocs.sqlite3")).unwrap()
}

/// An account from before the server held keys.
fn forget_held(dir: &tempfile::TempDir) {
    db(dir).execute("UPDATE users SET key_by_server = NULL", []).unwrap();
}

/// Waits until `sql` (one integer) gives `want`, without anybody logged in.
fn wait_db(dir: &tempfile::TempDir, sql: &str, want: i64) {
    let start = Instant::now();
    while db(dir).query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap() != want {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out on {sql}");
        std::thread::sleep(Duration::from_millis(20));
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
    // Taken in and read while nobody is logged in; stored encrypted.
    wait_db(&dir, "SELECT count(*) FROM documents WHERE status != 'pending'", 1);
    assert_eq!(std::fs::read_dir(dir.path().join("inbox")).unwrap().count(), 0);
    for blob in std::fs::read_dir(dir.path().join("blobs")).unwrap() {
        let raw = std::fs::read(blob.unwrap().path()).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"geheim"));
    }

    // There at login, with its name and date.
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
    // Files wait sealed until the next login.
    forget_held(&dir);

    let agent = Client::connect(&url, Some(&c.server_key())).unwrap();
    agent.send_to_inbox(&token, &key, &head("Weg.pdf"), b"%PDF-1.7 weg").unwrap();
    let raw = std::fs::read(std::fs::read_dir(dir.path().join("inbox")).unwrap().next().unwrap().unwrap().path());
    assert!(!raw.unwrap().windows(7).any(|w| w == b"Weg.pdf"));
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

#[test]
fn the_server_holds_keys_from_setup_login_and_recovery_and_needs_its_key_file() {
    let (url, code, dir) = serve();
    let held = |dir: &tempfile::TempDir| -> bool {
        db(dir).query_row("SELECT key_by_server IS NOT NULL FROM users", [], |r| r.get(0)).unwrap()
    };
    let c = Client::connect(&url, None).unwrap();
    let recovery = c.setup("mini", PW, &code).unwrap();
    assert!(held(&dir), "a new account is held from the start");

    // An account from before: held again after its next login, then files arrive without one.
    forget_held(&dir);
    c.login("mini", PW).unwrap();
    assert!(held(&dir));
    let (token, key) = c.pair_agent().unwrap();
    c.logout().unwrap();
    let agent = Client::connect(&url, Some(&c.server_key())).unwrap();
    agent.send_to_inbox(&token, &key, &head("Brief.pdf"), b"%PDF-1.7 eins").unwrap();
    wait_db(&dir, "SELECT count(*) FROM documents WHERE status != 'pending'", 1);

    // Recovery keeps the data key, and holds it again too.
    forget_held(&dir);
    c.recover("mini", &recovery, "a new long password").unwrap();
    assert!(held(&dir));

    // Without the key file the server refuses to start and changes nothing.
    let file = dir.path().join("storage-key");
    let saved = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    let err = uwudocs_server::AppState::open(dir.path()).err().unwrap().to_string();
    assert!(err.contains("storage-key is missing"), "{err}");
    assert!(!file.exists() && held(&dir));
    assert_eq!(db(&dir).query_row("SELECT count(*) FROM documents", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    std::fs::write(&file, saved).unwrap();
    uwudocs_server::AppState::open(dir.path()).unwrap();
    c.login("mini", "a new long password").unwrap();
    assert_eq!(c.documents().unwrap().len(), 1);
}
