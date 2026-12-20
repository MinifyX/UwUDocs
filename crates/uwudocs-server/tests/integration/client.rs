//! The apps' client (`uwudocs-core`) against the real server over a socket.

use uwudocs_core::{Client, Error};
use uwudocs_crypto::KdfParams;
use uwudocs_server::{AppState, app};

pub const PW: &str = "correct horse battery";

/// Starts a server on a free port in its own runtime; returns its address and setup code.
pub fn serve() -> (String, String, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let (url, code) = serve_dir(dir.path());
    (url, code, dir)
}

/// The same on an existing data directory (a restarted server).
pub fn serve_dir(dir: &std::path::Path) -> (String, String) {
    let mut st = AppState::open(dir).unwrap();
    st.kdf = KdfParams::INSECURE_FAST;
    let code = st.setup_code.clone();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, app(st)).await.unwrap();
        })
    });
    (format!("http://{addr}/"), code)
}

#[test]
fn client_round_trip_with_pinned_key() {
    let (url, code, _dir) = serve();
    let c = Client::connect(&url, None).unwrap();
    let pin = c.server_key();
    assert_eq!(Client::connect(&url, Some(&"00".repeat(32))).err(), Some(Error::KeyChanged));
    let c = Client::connect(&url, Some(&pin)).unwrap();

    assert_eq!(c.setup("mini", PW, "wrong").err(), Some(Error::Unauthorized));
    let recovery = c.setup("mini", PW, &code).unwrap();
    assert_eq!(c.login("mini", "wrong password!!").err(), Some(Error::Unauthorized));
    assert!(!c.logged_in());
    c.login("mini", PW).unwrap();

    let id = c.upload("Arztbrief März.pdf", "application/pdf", b"%PDF-1.7 hello").unwrap();
    let docs = c.documents().unwrap();
    assert_eq!(docs.len(), 1);
    assert_eq!((docs[0].id.as_str(), docs[0].filename.as_str()), (id.as_str(), "Arztbrief März.pdf"));
    assert_eq!(&**c.download(&id).unwrap(), b"%PDF-1.7 hello");
    assert_eq!(c.download(&"0".repeat(64)).err(), Some(Error::NotFound));
    c.delete(&id).unwrap();
    assert!(c.documents().unwrap().is_empty());

    // Imports keep their date; a date in the future is refused.
    let id = c.upload_dated("alt.pdf", "application/pdf", b"%PDF-1.7 old", Some(1_700_000_000)).unwrap();
    assert_eq!(c.documents().unwrap()[0].created_at, 1_700_000_000);
    assert!(matches!(c.status(&id).unwrap().as_str(), "pending" | "done" | "unreadable"));
    assert!(matches!(
        c.upload_dated("x.pdf", "application/pdf", b"x", Some(i64::MAX)),
        Err(Error::Server { status: 400, .. })
    ));

    // Areas by hand, and back to automatic sorting.
    assert!(c.areas().unwrap().is_empty());
    assert_eq!(
        c.set_area(&id, Some(&["nope".into()])).err().map(|e| matches!(e, Error::Server { status: 400, .. })),
        Some(true)
    );
    let doc = &c.documents().unwrap()[0];
    assert_eq!((doc.source.as_deref(), doc.areas.len(), doc.area_by_hand), (None, 0, false));
    c.delete(&id).unwrap();

    // A kept token takes up the session in a new client.
    let token = c.token().unwrap();
    let again = Client::connect(&url, Some(&pin)).unwrap();
    again.set_token(&token);
    assert!(again.documents().unwrap().is_empty());

    c.logout().unwrap();
    assert_eq!(again.documents().err(), Some(Error::Unauthorized));
    assert_eq!(c.documents().err(), Some(Error::Unauthorized));
    c.recover("mini", &recovery, "a new long password").unwrap();
    assert!(c.documents().unwrap().is_empty());
}
