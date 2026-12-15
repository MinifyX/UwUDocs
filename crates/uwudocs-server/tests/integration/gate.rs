use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;
use uwudocs_server::{AppState, app};

#[tokio::test]
async fn sealed_door_refuses_oversize_bodies_before_reading() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(AppState::open(dir.path()).unwrap());
    let huge = vec![0u8; uwudocs_server::documents::MAX_UPLOAD + 64 * 1024 + 1];
    let res = app.oneshot(Request::post("/api/sealed").body(Body::from(huge)).unwrap()).await.unwrap();
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn stalled_bodies_hold_almost_no_memory_budget() {
    use tokio::io::AsyncWriteExt;
    let dir = tempfile::tempdir().unwrap();
    let st = AppState::open(dir.path()).unwrap();
    let budget = st.memory_budget.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app(st)).await });
    // Each claims the largest allowed body and then sends nothing.
    let head = format!(
        "POST /api/sealed HTTP/1.1\r\nHost: docs.example.com\r\nContent-Length: {}\r\n\r\n",
        uwudocs_server::documents::MAX_UPLOAD
    );
    let mut conns = Vec::new();
    for _ in 0..10 {
        let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
        c.write_all(head.as_bytes()).await.unwrap();
        conns.push(c);
    }
    let held = 10 * 64 * 3;
    while budget.available_permits() > uwudocs_server::MEMORY_BUDGET_KIB - held {
        tokio::task::yield_now().await;
    }
    assert_eq!(budget.available_permits(), uwudocs_server::MEMORY_BUDGET_KIB - held);
}
